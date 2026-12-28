use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server
    Serve(cloudy::api::Config),
    /// Make thumbnails and searchable text for a server (needs ffmpeg, libvips, poppler and tesseract)
    Worker {
        #[arg(long, env = "BIND_ADDR", default_value = "127.0.0.1:8091")]
        bind_addr: String,
    },
    /// Exit 0 if the server on this machine answers (for container health checks)
    Healthcheck {
        #[arg(long, env = "BIND_ADDR", default_value = "127.0.0.1:8090")]
        bind_addr: String,
    },
    /// Bring files and shares over from a Nextcloud data folder (stop the server first)
    ImportNextcloud(cloudy::import::Args),
    /// Print a new SECRET_KEY
    GenKey,
    /// Switch password sign-in back on, if the other ways in stopped working
    ResetSignin {
        #[arg(long, env = "DATABASE_URL")]
        database_url: String,
    },
    /// Turn off two-factor sign-in for someone who lost their device and recovery codes
    Reset2fa {
        #[arg(long)]
        username: String,
        #[arg(long, env = "DATABASE_URL")]
        database_url: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "cloudy=info".into()))
        .init();
    match Cli::parse().command {
        Command::Serve(cfg) => cloudy::api::serve(cfg).await,
        Command::Worker { bind_addr } => cloudy::worker::serve(&bind_addr).await,
        Command::Healthcheck { bind_addr } => {
            anyhow::ensure!(healthy(&bind_addr), "not answering");
            Ok(())
        }
        Command::ImportNextcloud(args) => {
            let r = cloudy::import::run(&args).await?;
            for p in &r.problems {
                println!("! {p}");
            }
            println!("found:     {} files, {} bytes", r.files, r.bytes);
            if args.dry_run {
                println!("shares that can be imported: {}\ndry run: nothing was changed", r.shares);
            } else {
                println!("copied:    {}\nupdated:   {}\nunchanged: {}\nchecksums verified: {}\nshares:    {}", r.copied, r.updated, r.unchanged, r.verified, r.shares);
            }
            anyhow::ensure!(r.problems.is_empty(), "{} things need your attention (lines starting with !)", r.problems.len());
            Ok(())
        }
        Command::Reset2fa { username, database_url } => {
            let db = sqlx::PgPool::connect(&database_url).await?;
            anyhow::ensure!(cloudy::auth::reset_2fa(&db, &username).await?, "no such account: {username}");
            cloudy::audit::write(&db, "command line", "user_updated", &username, "2FA turned off").await;
            println!("two-factor sign-in is off for {username}");
            Ok(())
        }
        Command::ResetSignin { database_url } => {
            let db = sqlx::PgPool::connect(&database_url).await?;
            cloudy::signin::rescue(&db).await?;
            cloudy::audit::write(&db, "command line", "signin_settings", "password_login", "on").await;
            println!("password sign-in is on");
            Ok(())
        }
        Command::GenKey => {
            println!("{}", cloudy::crypto::new_key());
            Ok(())
        }
    }
}

/// The image has no shell or curl, so the binary checks itself.
fn healthy(bind_addr: &str) -> bool {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    let Some(port) = bind_addr.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) else { return false };
    let timeout = std::time::Duration::from_secs(3);
    let Ok(mut s) = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), timeout) else { return false };
    let mut status = [0u8; 12];
    s.set_read_timeout(Some(timeout)).is_ok()
        && s.write_all(b"GET /api/health HTTP/1.0\r\nHost: localhost\r\n\r\n").is_ok()
        && s.read_exact(&mut status).is_ok()
        && status.ends_with(b" 200")
}
