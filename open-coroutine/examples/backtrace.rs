use open_coroutine::task;

#[open_coroutine::main(event_loop_size = 1, max_size = 1)]
pub fn main() {
    #[cfg(feature = "ci")]
    let _guard = open_coroutine_core::common::ci::Guard::init();

    let join = task!(
        |_| {
            let trace = std::backtrace::Backtrace::force_capture().to_string();
            assert!(!trace.is_empty());
            assert!(!trace.contains("disabled backtrace"));
            println!("[coroutine] backtrace captured");
        },
        (),
    );
    assert_eq!(Some(()), join.join().expect("join failed"));
}
