//! Sharing this machine from a terminal or a script, without any window.

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use raydesk_client::{
    access::{Access, ROTATION_CHECK, hash_password},
    api::{Machine, Refused, Server, StatusCode, machine_path},
    host::{self, HostEvent, HostOptions},
    settings::{Settings, settings_path},
};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};
use tokio::{
    sync::mpsc,
    time::{Duration, interval, sleep},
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
    #[command(about = t!("cli.password"))]
    Password,
    #[command(about = t!("cli.run"))]
    Run {
        #[arg(help = t!("cli.server"))]
        #[arg(long)]
        server: Option<String>,
        #[arg(help = t!("cli.single_use"))]
        #[arg(long)]
        single_use: bool,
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
        }
        Action::Password => {
            eprintln!("{}", t!("cli.enter_password"));
            let mut typed = String::new();
            std::io::stdin().read_line(&mut typed)?;
            let settings_file = settings_path()?;
            let mut settings = Settings::load(&settings_file)?;
            settings.password_on = !typed.trim().is_empty();
            if settings.password_on {
                settings.password = Some(hash_password(&typed)?);
            }
            settings.save(&settings_file)?;
            if settings.password_on {
                println!("{}", t!("cli.password_set"));
            } else {
                println!("{}", t!("cli.password_removed"));
            }
        }
        Action::Run {
            server,
            single_use,
            unattended: _,
            inbox,
            fps,
            mbps,
            cpu,
        } => {
            let mut settings = Settings::load(&settings_path()?)?;
            settings.single_use |= single_use;
            let access = Access::new(&settings);
            remember_random(&access)?;
            let mut options = HostOptions {
                access,
                fps,
                mbps,
                cpu,
                ..Default::default()
            };
            if let Some(inbox) = inbox {
                options.inbox = inbox
            }
            let address = server
                .or_else(|| std::env::var("RAYDESK_SERVER").ok())
                .unwrap_or(settings.server);
            tokio::select! {
                result = asked_to_stop() => result?,
                result = serve(&path, address, &settings.key, options) => result?,
            }
        }
    }
    Ok(())
}

/// Ends when the user or the system asks this program to stop.
pub(crate) async fn asked_to_stop() -> std::io::Result<()> {
    #[cfg(unix)]
    let system = async {
        use tokio::signal::unix::{SignalKind, signal};
        signal(SignalKind::terminate())?.recv().await;
        Ok(())
    };
    #[cfg(not(unix))]
    let system = std::future::pending();
    let asked = tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        result = system => result,
    };
    if asked.is_ok() {
        std::thread::spawn(|| {
            // Something that does not answer must not keep the program alive.
            std::thread::sleep(Duration::from_secs(4));
            std::process::exit(1);
        });
    }
    asked
}

/// Keeps the random password for the next run, unless each is good for one caller only.
fn remember_random(access: &Access) -> Result<()> {
    let path = settings_path()?;
    let mut settings = Settings::load(&path)?;
    if let Some(random) = access.lasting()
        && settings.random.as_ref() != Some(&random)
    {
        settings.random = Some(random);
        settings.save(&path)?;
    }
    Ok(())
}

/// Shares this machine, which gets a number first when the server does not know it.
async fn serve(path: &Path, address: String, key: &str, options: HostOptions) -> Result<()> {
    let mut address = address;
    eprintln!("{}", t!("cli.sharing"));
    loop {
        let machine = if path.try_exists()? {
            Machine::load(path)?
        } else {
            ensure!(!address.is_empty(), t!("cli.no_server"));
            Server::new(&address)?.join(key, path).await?.1
        };
        let removed = share(machine, path, &options).await;
        removed.clear_local(path)?;
        address = removed.server;
    }
}

/// Runs until the server no longer knows the machine, which it returns then unless it belongs to
/// an organization.
async fn share(mut machine: Machine, path: &Path, options: &HostOptions) -> Machine {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut shown = String::new();
    let mut check = interval(ROTATION_CHECK);
    loop {
        // `raydesk pair` may have put this machine into an organization meanwhile.
        if let Ok(known) = Machine::load(path)
            && known.enrollment.token == machine.enrollment.token
        {
            machine = known;
        }
        let current = machine.clone();
        let session = host::serve_once(&current, options.clone(), tx.clone());
        tokio::pin!(session);
        let mut waiting = false;
        let result = loop {
            tokio::select! {
                result=&mut session=>break result,
                // Whoever is in control must not read the next password in the terminal.
                _=check.tick(), if waiting=>{
                    if options.access.rotate(SystemTime::now()) {
                        if let Err(e) = remember_random(&options.access) {
                            eprintln!("{e:#}");
                        }
                        announce(&machine, &options.access, &mut shown);
                    }
                }
                Some(event)=rx.recv()=>match event {
                    HostEvent::Ready(news)=>{
                        if let Some(news) = news {
                            if let Err(e) = news.store(path) {
                                eprintln!("{e:#}");
                            }
                            machine = news;
                        }
                        eprintln!("{}", t!("cli.online"));
                        announce(&machine, &options.access, &mut shown);
                        waiting = true;
                    }
                    HostEvent::Active(user)=>{
                        eprintln!("{}", t!("cli.active", user = user));
                        waiting = false;
                    }
                    HostEvent::FileReceived{name,..}=>eprintln!("{}", t!("cli.received", name = name)),
                },
            }
        };
        match result {
            // A machine leaves its organization only when its user says so.
            Err(e) if machine.is_free() && Refused::is(&e, StatusCode::UNAUTHORIZED) => {
                return machine;
            }
            Err(e) => {
                eprintln!("{}", t!("cli.connection_ended", reason = e : {:#}));
                sleep(Duration::from_secs(3)).await;
            }
            Ok(()) => {
                eprintln!("{}", t!("cli.disconnected"));
                sleep(Duration::from_millis(250)).await;
            }
        }
    }
}

/// Prints how to reach this machine when that is new.
fn announce(machine: &Machine, access: &Access, shown: &mut String) {
    let known = &machine.enrollment;
    let mut text = t!("cli.number", number = known.id, password = access.random()).into_owned();
    if !known.account.is_empty() {
        text = format!("{text}\n{}", t!("cli.owned", account = known.account));
    }
    if text != *shown {
        eprintln!("{text}");
        *shown = text;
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
        let args = Args::parse_from(["raydesk", "password"]);
        assert!(matches!(args.action, Some(Action::Password)));
    }
}
