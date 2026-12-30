//! Sharing this machine from a terminal or a script, without any window.

use anyhow::Result;
use clap::{Parser, Subcommand};
use raydesk_client::{
    access::Access,
    api::{Machine, Server, machine_path},
    host::{self, HostEvent, HostOptions},
    settings::{Settings, settings_path},
};
use std::path::PathBuf;
use tokio::{
    sync::mpsc,
    time::{Duration, sleep},
};

#[derive(Parser)]
#[command(version, about = t!("cli.about"))]
pub(crate) struct Args {
    #[arg(help = t!("cli.config"))]
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[arg(help = t!("cli.tray"))]
    #[arg(long)]
    pub(crate) tray: bool,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    #[command(about = t!("cli.pair"))]
    Pair {
        #[arg(long)]
        server: String,
        #[arg(long)]
        name: String,
    },
    #[command(about = t!("cli.unpair"))]
    Unpair {
        #[arg(help = t!("cli.unpair_local"))]
        #[arg(long)]
        local: bool,
    },
    #[command(about = t!("cli.run"))]
    Run {
        /// Earlier versions needed it to run without anyone at the terminal.
        #[arg(long, hide = true)]
        unattended: bool,
        #[arg(long)]
        inbox: Option<PathBuf>,
        #[arg(long,default_value_t=60,value_parser=clap::value_parser!(u32).range(1..=120))]
        fps: u32,
        #[arg(help = t!("cli.run_mbps"))]
        #[arg(long,default_value_t=15,value_parser=clap::value_parser!(u32).range(1..=100))]
        mbps: u32,
        #[arg(help = t!("cli.run_cpu"))]
        #[arg(long)]
        cpu: bool,
    },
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
            eprintln!("{}", t!("cli.enter_code"));
            let mut code = String::new();
            std::io::stdin().read_line(&mut code)?;
            let m = server.pair(&name, &code, &path).await?;
            println!(
                "{}",
                t!(
                    "cli.paired",
                    organization = m.enrollment.organization,
                    id = m.enrollment.id,
                    account = m.enrollment.account
                )
            );
        }
        Action::Unpair { local } => {
            let machine = Machine::load(&path)?;
            if local {
                machine.clear_local(&path)?;
                println!("{}", t!("cli.unpaired_here"));
            } else {
                machine.unpair(&path).await?;
                println!("{}", t!("cli.unpaired"));
            }
            // The password was meant for the accounts of that organization.
            let path = settings_path()?;
            let mut settings = Settings::load(&path)?;
            if settings.password.take().is_some() {
                settings.save(&path)?;
            }
        }
        Action::Run {
            unattended: _,
            inbox,
            fps,
            mbps,
            cpu,
        } => {
            let machine = Machine::load(&path)?;
            let password = settings_path()
                .and_then(|path| Settings::load(&path))
                .map(|settings| settings.password)
                .unwrap_or_default();
            let mut options = HostOptions {
                access: Access::new(password),
                fps,
                mbps,
                cpu,
                ..Default::default()
            };
            if let Some(inbox) = inbox {
                options.inbox = inbox
            }
            eprintln!(
                "{}",
                t!(
                    "cli.sharing",
                    organization = machine.enrollment.organization
                )
            );
            eprintln!(
                "{}",
                if machine.enrollment.account.is_empty() {
                    t!("cli.direct_unknown")
                } else {
                    t!("cli.direct", account = machine.enrollment.account)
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
    let mut shown = String::new();
    loop {
        let session = host::serve_once(machine, options.clone(), tx.clone());
        tokio::pin!(session);
        let result = loop {
            tokio::select! {
                result=&mut session=>break result,
                Some(event)=rx.recv()=>match event {
                    HostEvent::Ready=>{
                        eprintln!("{}", t!("cli.online"));
                        let code = options.access.code();
                        if code != shown {
                            eprintln!("{}", t!("cli.code", code = code));
                            shown = code;
                        }
                    }
                    HostEvent::Active(user)=>eprintln!("{}", t!("cli.active", user = user)),
                    HostEvent::FileReceived{name,..}=>eprintln!("{}", t!("cli.received", name = name)),
                },
            }
        };
        if let Err(err) = result {
            eprintln!("{}", t!("cli.connection_ended", reason = err : {:#}));
            sleep(Duration::from_secs(3)).await;
        } else {
            eprintln!("{}", t!("cli.disconnected"));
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
