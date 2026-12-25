use crate::io::operator::Operator;
use slab::Slab;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_HANDLE, HANDLE};
use windows_sys::Win32::Networking::WinSock::{
    LINGER, SO_LINGER, SOCKET, SOL_SOCKET, WSAECONNRESET, closesocket, recv, send, setsockopt,
};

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
    // Drain the echo of the terminator before closing: closing with unread
    // data makes the kernel send RST and the server's final recv observes
    // ECONNRESET instead of a clean EOF.
    let mut echo = [0u8; 1];
    stream.read_exact(&mut echo).expect("Failed to read echo!");
    assert_eq!(b'e', echo[0]);
    println!("client closed");
}

struct ListenerGuard(Option<TcpListener>);

impl ListenerGuard {
    fn new(listener: TcpListener) -> Self {
        Self(Some(listener))
    }

    fn fd(&self) -> SOCKET {
        self.0.as_ref().expect("listener exists").as_raw_socket() as SOCKET
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.0.as_ref().expect("listener exists").local_addr()
    }
}

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        if let Some(listener) = self.0.take() {
            let fd = listener.as_raw_socket() as SOCKET;
            drop(listener);
            _ = super::OVERLAPPED_SOCKETS.remove(&fd);
            _ = super::BOUND_SOCKETS.remove(&fd);
        }
    }
}

/// Raw `closesocket` bypasses the syscall cleanup layer; mirror its operator
/// bookkeeping cleanup so recycled socket values cannot inherit stale state.
fn close_socket(fd: SOCKET) {
    if unsafe { closesocket(fd) } == 0 {
        _ = super::OVERLAPPED_SOCKETS.remove(&fd);
        _ = super::BOUND_SOCKETS.remove(&fd);
    }
}

fn close_failed_token(token_alloc: &mut Slab<Token>, bufpool: &mut Vec<usize>, token_index: usize) {
    if let Some(token) = token_alloc.try_remove(token_index) {
        match token {
            Token::Read { fd, buf_index } | Token::Write { fd, buf_index, .. } => {
                bufpool.push(buf_index);
                close_socket(fd);
            }
            Token::Accept => {}
        }
    }
}

fn crate_server2(server_started: Arc<(Mutex<Option<SocketAddr>>, Condvar)>) -> anyhow::Result<()> {
    let operator = Operator::new(0)?;
    let listener = ListenerGuard::new(TcpListener::bind("127.0.0.1:0")?);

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
        listener.fd(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    )?;

    let mut first = true;
    loop {
        let (_, cq, _) = operator.select(None, 1)?;
        for cqe in &cq {
            let token_index = cqe.token;
            let token = token_alloc[token_index as _].clone();
            match token {
                Token::Accept => {
                    if cqe.result < 0 {
                        close_failed_token(&mut token_alloc, &mut bufpool, token_index as _);
                        anyhow::bail!("server accept failed: {}", cqe.result);
                    }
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
                    token_alloc[token_index as _] = Token::Read { fd, buf_index };
                    if first {
                        unsafe {
                            let len = recv(
                                fd,
                                buf.as_mut_ptr().cast(),
                                i32::try_from(buf.len()).expect("buf len overflow"),
                                0,
                            );
                            assert!(
                                len > 0,
                                "initial recv failed: {}",
                                std::io::Error::last_os_error()
                            );
                            let sent = send(fd, buf.as_ptr().cast(), len, 0);
                            assert_eq!(
                                len,
                                sent,
                                "initial send failed: {}",
                                std::io::Error::last_os_error()
                            );
                        }
                        first = false;
                    }
                    if let Err(err) =
                        operator.recv(token_index, fd, buf.as_mut_ptr() as _, buf.len() as _, 0)
                    {
                        close_failed_token(&mut token_alloc, &mut bufpool, token_index as _);
                        return Err(err.into());
                    }
                }
                Token::Read { fd, buf_index } => {
                    println!("server received");
                    let ret = cqe.result;
                    if ret < 0 {
                        close_failed_token(&mut token_alloc, &mut bufpool, token_index as _);
                        anyhow::bail!("server recv failed: {}", ret);
                    }
                    if ret == 0 {
                        bufpool.push(buf_index);
                        _ = token_alloc.remove(token_index as _);
                        println!("shutdown connection1");
                        close_socket(fd);
                        println!("Server closed1");
                        return Ok(());
                    }
                    let len = usize::try_from(ret).expect("recv result overflow");
                    let buf = &buf_alloc[buf_index];
                    token_alloc[token_index as _] = Token::Write {
                        fd,
                        buf_index,
                        len,
                        offset: 0,
                    };
                    if let Err(err) = operator.send(token_index, fd, buf.as_ptr() as _, len as _, 0)
                    {
                        close_failed_token(&mut token_alloc, &mut bufpool, token_index as _);
                        return Err(err.into());
                    }
                }
                Token::Write {
                    fd,
                    buf_index,
                    offset,
                    len,
                } => {
                    println!("server sent");
                    let write_len = match usize::try_from(cqe.result) {
                        Ok(write_len) if write_len > 0 => write_len,
                        _ => {
                            close_failed_token(&mut token_alloc, &mut bufpool, token_index as _);
                            anyhow::bail!("server send failed: {}", cqe.result);
                        }
                    };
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
                        token_alloc[token_index as _] = Token::Read { fd, buf_index };
                        if let Err(err) =
                            operator.recv(token_index, fd, buf.as_mut_ptr() as _, buf.len() as _, 0)
                        {
                            close_failed_token(&mut token_alloc, &mut bufpool, token_index as _);
                            return Err(err.into());
                        }
                    } else {
                        let offset = offset + write_len;
                        let len = len - offset;
                        let buf = &buf_alloc[buf_index][offset..];
                        token_alloc[token_index as _] = Token::Write {
                            fd,
                            buf_index,
                            offset,
                            len,
                        };
                        if let Err(err) =
                            operator.send(token_index, fd, buf.as_ptr() as _, len as _, 0)
                        {
                            close_failed_token(&mut token_alloc, &mut bufpool, token_index as _);
                            return Err(err.into());
                        }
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

#[test]
fn failed_recv_completion_reports_error() -> anyhow::Result<()> {
    const ACCEPT_TOKEN: u64 = 1;
    const RECV_TOKEN: u64 = 2;
    let operator = Operator::new(0)?;
    let listener = ListenerGuard::new(TcpListener::bind("127.0.0.1:0")?);
    let listener_fd = listener.fd();
    let addr = listener.local_addr()?;
    let (ready_tx, ready_rx) = mpsc::channel();
    let client = std::thread::spawn(move || -> anyhow::Result<()> {
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
        ready_rx.recv_timeout(Duration::from_secs(3))?;
        let linger = LINGER {
            l_onoff: 1,
            l_linger: 0,
        };
        let ret = unsafe {
            setsockopt(
                stream.as_raw_socket() as SOCKET,
                SOL_SOCKET,
                SO_LINGER,
                std::ptr::from_ref(&linger).cast(),
                i32::try_from(size_of::<LINGER>()).expect("linger size overflow"),
            )
        };
        anyhow::ensure!(
            ret == 0,
            "setsockopt(SO_LINGER) failed: {}",
            std::io::Error::last_os_error()
        );
        drop(stream);
        Ok(())
    });

    let timeout = Some(Duration::from_secs(3));
    operator.accept(
        ACCEPT_TOKEN,
        listener_fd,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    )?;
    let (_, cq, _) = operator.select(timeout, 1)?;
    anyhow::ensure!(cq.len() == 1, "expected accept completion");
    anyhow::ensure!(
        cq[0].token == ACCEPT_TOKEN && cq[0].result > 0,
        "accept failed: token={} result={}",
        cq[0].token,
        cq[0].result
    );
    let fd = cq[0].socket;

    let mut buf = [0u8; 16];
    operator.recv(
        RECV_TOKEN,
        fd,
        buf.as_mut_ptr().cast(),
        i32::try_from(buf.len()).expect("buf len overflow"),
        0,
    )?;
    ready_tx.send(())?;

    let (_, cq, _) = operator.select(timeout, 1)?;
    anyhow::ensure!(cq.len() == 1, "expected recv completion");
    anyhow::ensure!(
        cq[0].token == RECV_TOKEN,
        "unexpected token {}",
        cq[0].token
    );
    anyhow::ensure!(
        cq[0].result == -i64::from(WSAECONNRESET),
        "failed recv completion reported {}, expected {}",
        cq[0].result,
        -i64::from(WSAECONNRESET)
    );
    client.join().expect("client thread panicked")?;
    close_socket(fd);
    Ok(())
}

#[test]
fn drop_closes_completion_port() -> anyhow::Result<()> {
    let operator = Operator::new(0)?;
    let iocp = operator.iocp;
    drop(operator);
    let closed = unsafe { CloseHandle(iocp) };
    anyhow::ensure!(
        closed == 0,
        "completion port handle was not closed when Operator dropped"
    );
    let err = std::io::Error::last_os_error();
    anyhow::ensure!(
        err.raw_os_error() == i32::try_from(ERROR_INVALID_HANDLE).ok(),
        "unexpected error closing dropped completion port: {err}"
    );
    Ok(())
}

#[test]
fn add_handle_rejects_socket_bound_to_another_operator() -> anyhow::Result<()> {
    let operator1 = Operator::new(0)?;
    let operator2 = Operator::new(0)?;
    let listener = ListenerGuard::new(TcpListener::bind("127.0.0.1:0")?);
    let handle = listener.fd() as HANDLE;
    operator1.add_handle(handle)?;
    operator1.add_handle(handle)?;
    let err = operator2
        .add_handle(handle)
        .expect_err("socket bound to operator1 must be rejected by operator2");
    anyhow::ensure!(
        err.kind() == ErrorKind::WouldBlock,
        "unexpected error binding to another operator: {err}"
    );
    Ok(())
}
