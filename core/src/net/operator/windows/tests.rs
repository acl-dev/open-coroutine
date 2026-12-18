use crate::net::operator::Operator;
use slab::Slab;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows_sys::Win32::Networking::WinSock::SOCKET;

#[derive(Clone, Debug)]
enum Token {
    Accept,
    Read {
        fd: SOCKET,
        buf_index: usize,
    },
    Write {
        fd: SOCKET,
        buf_index: usize,
        offset: usize,
        len: usize,
    },
}

fn crate_client(server_started: Arc<(Mutex<Option<SocketAddr>>, Condvar)>) {
    //等服务端起来
    let socket = {
        let (lock, cvar) = &*server_started;
        let guard = cvar
            .wait_while(lock.lock().unwrap(), |addr| addr.is_none())
            .unwrap();
        guard.unwrap()
    };
    let mut stream = TcpStream::connect_timeout(&socket, Duration::from_secs(3))
        .unwrap_or_else(|_| panic!("connect to {} failed !", socket));
    let mut data: [u8; 512] = [b'1'; 512];
    data[511] = b'\n';
    let mut buffer: Vec<u8> = Vec::with_capacity(512);
    for _ in 0..3 {
        //写入stream流，如果写入失败，提示"写入失败"
        assert_eq!(512, stream.write(&data).expect("Failed to write!"));
        print!("Client Send: {}", String::from_utf8_lossy(&data[..]));

        let mut reader = BufReader::new(&stream);
        //一直读到换行为止（b'\n'中的b表示字节），读到buffer里面
        assert_eq!(
            512,
            reader
                .read_until(b'\n', &mut buffer)
                .expect("Failed to read into buffer")
        );
        print!("Client Received: {}", String::from_utf8_lossy(&buffer[..]));
        assert_eq!(&data, &buffer as &[u8]);
        buffer.clear();
    }
    //发送终止符
    assert_eq!(1, stream.write(&[b'e']).expect("Failed to write!"));
    println!("client closed");
}

fn crate_server2(server_started: Arc<(Mutex<Option<SocketAddr>>, Condvar)>) -> anyhow::Result<()> {
    let operator = Operator::new(0)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;

    let mut bufpool = Vec::with_capacity(64);
    let mut buf_alloc = Slab::with_capacity(64);
    let mut token_alloc = Slab::with_capacity(64);

    let local_addr = listener.local_addr()?;
    println!("listen {}", local_addr);
    {
        let (lock, cvar) = &*server_started;
        let mut addr = lock.lock().unwrap();
        *addr = Some(local_addr);
        cvar.notify_one();
    }

    operator.accept(
        token_alloc.insert(Token::Accept) as _,
        listener.as_raw_socket() as _,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    )?;

    let mut first = true;
    loop {
        let (_, mut cq, _) = operator.select(None, 1)?;
        for cqe in &mut cq {
            let token_index = cqe.token;
            let token = &mut token_alloc[token_index as _];
            match token.clone() {
                Token::Accept => {
                    println!("server accepted");
                    let fd = cqe.socket;
                    let (buf_index, buf) = match bufpool.pop() {
                        Some(buf_index) => (buf_index, &mut buf_alloc[buf_index]),
                        None => {
                            let buf = vec![0u8; 2048].into_boxed_slice();
                            let buf_entry = buf_alloc.vacant_entry();
                            let buf_index = buf_entry.key();
                            (buf_index, buf_entry.insert(buf))
                        }
                    };
                    *token = Token::Read { fd, buf_index };
                    if first {
                        unsafe {
                            let len = (*crate::common::constants::windows::recv)(
                                fd,
                                buf.as_mut_ptr() as _,
                                buf.len() as _,
                                0,
                            );
                            assert_ne!(0, len);
                            assert_ne!(
                                0,
                                (*crate::common::constants::windows::send)(
                                    fd,
                                    buf.as_ptr() as _,
                                    len,
                                    0
                                )
                            );
                        }
                        first = false;
                    }
                    operator.recv(token_index, fd, buf.as_mut_ptr() as _, buf.len() as _, 0)?;
                }
                Token::Read { fd, buf_index } => {
                    println!("server received");
                    let ret = cqe.result as _;
                    if ret == 0 {
                        bufpool.push(buf_index);
                        _ = token_alloc.remove(token_index as _);
                        println!("shutdown connection1");
                        _ = unsafe { (*crate::common::constants::windows::closesocket)(fd) };
                        println!("Server closed1");
                        return Ok(());
                    } else {
                        let len = ret;
                        let buf = &buf_alloc[buf_index];
                        *token = Token::Write {
                            fd,
                            buf_index,
                            len,
                            offset: 0,
                        };
                        operator.send(token_index, fd, buf.as_ptr() as _, len as _, 0)?;
                    }
                }
                Token::Write {
                    fd,
                    buf_index,
                    offset,
                    len,
                } => {
                    println!("server sent");
                    let write_len = cqe.result as usize;
                    if offset + write_len >= len {
                        bufpool.push(buf_index);
                        let (buf_index, buf) = match bufpool.pop() {
                            Some(buf_index) => (buf_index, &mut buf_alloc[buf_index]),
                            None => {
                                let buf = vec![0u8; 2048].into_boxed_slice();
                                let buf_entry = buf_alloc.vacant_entry();
                                let buf_index = buf_entry.key();
                                (buf_index, buf_entry.insert(buf))
                            }
                        };
                        *token = Token::Read { fd, buf_index };
                        if operator
                            .recv(token_index, fd, buf.as_mut_ptr() as _, buf.len() as _, 0)
                            .is_err()
                        {
                            bufpool.push(buf_index);
                            _ = token_alloc.remove(token_index as _);
                            println!("shutdown connection2");
                            _ = unsafe { (*crate::common::constants::windows::closesocket)(fd) };
                            println!("Server closed2");
                            return Ok(());
                        }
                    } else {
                        let offset = offset + write_len;
                        let len = len - offset;
                        let buf = &buf_alloc[buf_index][offset..];
                        *token = Token::Write {
                            fd,
                            buf_index,
                            offset,
                            len,
                        };
                        operator.send(token_index, fd, buf.as_ptr() as _, len as _, 0)?;
                    };
                }
            }
        }
    }
}

#[test]
fn framework() -> anyhow::Result<()> {
    #[cfg(feature = "log")]
    let _ = tracing_subscriber::fmt()
        .with_thread_names(true)
        .with_line_number(true)
        .with_timer(tracing_subscriber::fmt::time::OffsetTime::new(
            time::UtcOffset::from_hms(8, 0, 0).expect("create UtcOffset failed !"),
            time::format_description::well_known::Rfc2822,
        ))
        .try_init();
    let server_started = Arc::new((Mutex::new(None), Condvar::new()));
    let clone = server_started.clone();
    let handle = std::thread::spawn(move || crate_server2(clone));
    std::thread::spawn(move || crate_client(server_started))
        .join()
        .expect("client has error");
    handle.join().expect("server has error")
}
