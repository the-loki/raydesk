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
#[command(version, about = "Raydesk 被控端 · 关闭本程序即可停止共享")]
struct Args {
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    action: Action,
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
    /// 在当前用户的图形会话中共享桌面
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

fn main() -> Result<()> {
    // SAFETY: the runtime and desktop have not been started yet.
    unsafe { raydesk_client::configure_video_memory() };
    run()
}

#[tokio::main(worker_threads = 3)]
async fn run() -> Result<()> {
    let args = Args::parse();
    let path = match args.config {
        Some(p) => p,
        None => machine_path()?,
    };
    match args.action {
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
