//! Manual check against a real Arcane desktop app.
//!
//! `cargo run --example client_init -- <game id>`

use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use arcane_sdk::ArcaneClient;

fn main() -> ExitCode {
    let game_id = std::env::args().nth(1).unwrap_or_default();
    match ArcaneClient::init(&game_id) {
        Ok(client) => {
            println!("ownership   {}", client.ownership());
            println!("owned       {}", client.is_owned());
            println!("game_id     {}", client.game_id());
            println!("user_id     {:?}", client.user_id());
            println!("device_hash {}", client.device_hash());
            println!("expires_at  {:?}", client.ticket_expires_at());
            println!("checked_at  {}", client.checked_at());

            client.set_graphics("2560x1440", "high");

            for _ in 0..600 {
                client.frame();
                thread::sleep(Duration::from_millis(5));
            }

            let session = client.session();
            println!();
            println!("tracking    {}", session.tracking);
            println!("session_id  {:?}", session.session_id);
            println!("played_secs {}", session.played_seconds);
            println!("sampling    {}", session.fps_sampling);
            println!("samples     {}", session.samples_taken);
            println!("last_fps    {:?}", session.last_fps_avg);

            client.shutdown();
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("init failed: {err}");
            eprintln!();
            eprintln!("code      {}", err.code());
            eprintln!("message   {}", err.message());
            eprintln!("hint      {}", err.hint().unwrap_or("—"));
            eprintln!("retryable {}", err.is_retryable());
            for (key, value) in err.context() {
                eprintln!("  {key} = {value}");
            }
            eprintln!();
            eprintln!("json      {}", err.to_json());
            ExitCode::FAILURE
        }
    }
}
