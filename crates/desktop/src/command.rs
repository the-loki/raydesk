//! Sharing this machine from a terminal or a script, without any window.

use anyhow::Result;
use clap::{Parser, Subcommand};
use raydesk_client::{
    api::{Machine, Server, machine_path},
    host::{self, HostEvent, HostOptions},
};
use std::{path::PathBuf, time::Instant};
use tokio::{
    sync::mpsc,
    time::{Duration, sleep},
};

#[derive(Parser)]
#[command(version, about = "Raydesk 远程桌面 · 不带命令时打开桌面应用")]
pub(crate) struct Args {
    /// 改用指定的配对文件，只对命令有效
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// 只在托盘中启动，不打开窗口
    #[arg(long)]
    pub(crate) tray: bool,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// 在本机输入组织所有者提供的一次性配对码
    Pair {
        #[arg(long)]
        server: String,
        #[arg(long)]
        name: String,
    },
    /// 从组织中移除此设备并清除本机凭据
    Unpair {
        /// 离线时仅清除本机凭据，服务器记录需由组织所有者撤销
        #[arg(long)]
        local: bool,
    },
    /// 在当前用户的图形会话中共享桌面，关闭程序即停止
    Run {
        /// 允许已配对组织的成员在本进程运行期间免确认控制
        #[arg(long)]
        unattended: bool,
        #[arg(long)]
        inbox: Option<PathBuf>,
        #[arg(long,default_value_t=60,value_parser=clap::value_parser!(u32).range(1..=120))]
        fps: u32,
        /// 视频目标码率，单位 Mbit/s
        #[arg(long,default_value_t=15,value_parser=clap::value_parser!(u32).range(1..=100))]
        mbps: u32,
        /// 关闭硬件编码
        #[arg(long)]
        cpu: bool,
    },
}

// A blocking terminal read must not keep the async runtime alive on Ctrl+C.
fn answers(unattended: bool) -> mpsc::Receiver<(Instant, bool)> {
    let (tx, rx) = mpsc::channel(8);
    if !unattended {
        std::thread::spawn(move || {
            for line in std::io::stdin().lines() {
                let Ok(line) = line else { break };
                if tx.is_closed() {
                    break;
                }
                let _ = tx.try_send((Instant::now(), line.trim() == "yes"));
            }
        });
    }
    rx
}

impl Args {
    /// Runs the command of this call. Without one the desktop application should start.
    pub(crate) fn run(self) -> Option<Result<()>> {
        let action = self.action?;
        Some(run(action, self.config))
    }
}

#[tokio::main(worker_threads = 3)]
async fn run(action: Action, config: Option<PathBuf>) -> Result<()> {
    let path = match config {
        Some(p) => p,
        None => machine_path()?,
    };
    match action {
        Action::Pair { server, name } => {
            let server = Server::new(&server)?;
            eprintln!("请输入配对码。登记后，所在组织的成员可以请求控制本机。");
            let mut code = String::new();
            std::io::stdin().read_line(&mut code)?;
            let m = server.pair(&name, &code, &path).await?;
            println!(
                "已登记到「{}」，设备编号 {}",
                m.enrollment.organization, m.enrollment.id
            );
        }
        Action::Unpair { local } => {
            let machine = Machine::load(&path)?;
            if local {
                machine.clear_local(&path)?;
                println!("已清除本机配对信息，服务器登记仍需由组织所有者移除。");
            } else {
                machine.unpair(&path).await?;
                println!("已解除配对。");
            }
        }
        Action::Run {
            unattended,
            inbox,
            fps,
            mbps,
            cpu,
        } => {
            let machine = Machine::load(&path)?;
            let mut options = HostOptions {
                unattended,
                fps,
                mbps,
                cpu,
                ..Default::default()
            };
            if let Some(inbox) = inbox {
                options.inbox = inbox
            }
            eprintln!(
                "共享组织「{}」，{}。按 Ctrl+C 停止共享。",
                machine.enrollment.organization,
                if unattended {
                    "已允许无人值守控制"
                } else {
                    "每次连接均需确认"
                }
            );
            tokio::select! {
                result = tokio::signal::ctrl_c() => result?,
                _ = share(&machine, options) => {},
            }
        }
    }
    Ok(())
}

async fn share(machine: &Machine, options: HostOptions) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut lines = answers(options.unattended);
    loop {
        let session = host::serve_once(machine, options.clone(), tx.clone());
        tokio::pin!(session);
        let mut pending = None;
        let result = loop {
            tokio::select! {
                result=&mut session=>break result,
                Some(event)=rx.recv()=>match event {
                    HostEvent::Ready=>eprintln!("已上线，等待连接"),
                    HostEvent::Request{user,reply}=>{
                        pending=Some((Instant::now(),reply));
                        eprintln!("「{user}」请求控制桌面、交换剪贴板和文件。输入 yes 允许本次连接，其他输入拒绝。");
                    }
                    HostEvent::Active(user)=>eprintln!("正在与「{user}」共享桌面"),
                    HostEvent::FileReceived{name,..}=>eprintln!("已接收文件 {name}"),
                },
                line=lines.recv(),if pending.is_some()=>{
                    if line.is_some_and(|(time,_)| time < pending.as_ref().unwrap().0) {
                        continue;
                    }
                    let (_,reply)=pending.take().unwrap();
                    let _=reply.send(line.is_some_and(|(_,allow)|allow));
                }
            }
        };
        if let Err(err) = result {
            eprintln!("连接结束，{err:#}");
            sleep(Duration::from_secs(3)).await;
        } else {
            eprintln!("已断开");
            sleep(Duration::from_millis(250)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Args};
    use clap::Parser;

    #[test]
    fn only_a_command_keeps_the_desktop_application_from_starting() {
        assert!(Args::parse_from(["raydesk"]).run().is_none());
        let args = Args::parse_from(["raydesk", "--config", "x.json", "run", "--unattended"]);
        assert_eq!(args.config.as_deref(), Some("x.json".as_ref()));
        assert!(matches!(
            args.action,
            Some(Action::Run {
                unattended: true,
                fps: 60,
                mbps: 15,
                ..
            })
        ));
        assert!(Args::try_parse_from(["raydesk", "run", "--fps", "0"]).is_err());
    }
}
