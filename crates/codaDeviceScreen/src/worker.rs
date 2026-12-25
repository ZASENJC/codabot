//! 工作进程入口：把 stdin 指令和 UU 观测依次交给主线程上的会话。
use crate::{
    mainLoop,
    protocol::{Event, Reply, Request, State},
    session::Session,
    uu, window,
};
use std::{
    cell::RefCell,
    io::{BufRead, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

thread_local! {
    static worker: RefCell<Option<(Session, State)>> = const { RefCell::new(None) };
}

pub fn run(directory: PathBuf) -> i32 {
    window::prepare();
    let session = Session::new(directory);
    let state = session.state();
    emit(&Event::State { state: state.clone() });
    worker.set(Some((session, state)));

    // 主线程忙于建屏时只保留最新一次观测。
    let latest = Arc::new(Mutex::new(None));
    let log = uu::watch(move |observation| {
        let mut slot = latest.lock().unwrap_or_else(|e| e.into_inner());
        if slot.replace(observation).is_none() {
            let latest = latest.clone();
            mainLoop::post(move || {
                let observation = latest.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(observation) = observation {
                    withSession(|session| session.observe(observation));
                }
            });
        }
    });
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let Ok(request) = serde_json::from_str::<Request>(&line) else {
                tracing::warn!("忽略无法识别的指令");
                continue;
            };
            mainLoop::post(move || {
                withSession(|session| {
                    let reply = session
                        .handle(request.command)
                        .unwrap_or_else(|message| Reply::Failed { message });
                    emit(&Event::Reply { id: request.id, reply });
                });
            });
        }
        // 宿主退出或关闭管道：撤屏并放回窗口后结束。
        mainLoop::post(move || {
            withSession(Session::shutdown);
            if let Some(mut log) = log {
                let _ = log.kill();
            }
            std::process::exit(0);
        });
    });
    mainLoop::run();
    0
}

fn withSession(work: impl FnOnce(&mut Session)) {
    worker.with_borrow_mut(|slot| {
        let Some((session, last)) = slot else { return };
        work(session);
        let state = session.state();
        if state != *last {
            emit(&Event::State { state: state.clone() });
            *last = state;
        }
    });
}

/// 系统要求退出：先转告宿主，再撤屏并放回窗口。正在处理别的指令时来不及收尾，下次启动按记录还原。
#[cfg(target_os = "macos")]
pub fn quitRequested() {
    tracing::info!("收到系统退出请求，转告宿主");
    emit(&Event::Quit);
    worker.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut()
            && let Some((session, _)) = slot.as_mut()
        {
            session.shutdown();
        }
    });
}

fn emit(event: &Event) {
    if let Ok(line) = serde_json::to_string(event) {
        // 宿主已退出时 stdin 会随之关闭并触发收尾，这里不重复处理写入失败。
        let _ = writeln!(std::io::stdout().lock(), "{line}");
    }
}
