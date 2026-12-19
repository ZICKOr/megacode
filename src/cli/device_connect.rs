use std::io::Write;

use anyhow::{Context, Result, bail};
use rand::Rng;

pub async fn run(port: u16, url: Option<String>, password: Option<String>) -> Result<()> {
    let ngrok_url = if let Some(ref url) = url {
        url.clone()
    } else {
        print!("Enter your ngrok/Tailscale URL: ");
        std::io::stdout().flush()?;
        let mut input = String::new();
        std::io::stdin().read_line(&mut input)?;
        let trimmed = input.trim().to_string();
        if trimmed.is_empty() {
            bail!(
                "No URL provided. Run `ngrok http {port}` first, then:\n  \
                 megacode device-connect --url https://xxx.ngrok.app\n\
                 Or use Tailscale:\n  \
                 megacode device-connect --url http://$Tailscale_IP"
            );
        }
        trimmed
    };

    println!("\n=== MegaCode Device Connect ===\n");
    println!("Public URL:   {ngrok_url}");
    println!("Local port:   127.0.0.1:{port}");

    let password = password.unwrap_or_else(generate_password);

    // Spawn the bridge as a child process
    let host = "0.0.0.0";
    let mut child = tokio::process::Command::new(std::env::current_exe()?)
        .arg("mobile-serve")
        .arg("--host")
        .arg(host)
        .arg("--port")
        .arg(port.to_string())
        .arg("--password")
        .arg(&password)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| "failed to start mobile-serve child process")?;

    // Wait for bridge to be ready
    print!("\nWaiting for bridge to start...");
    let mut tried = 0;
    while tried < 30 {
        tried += 1;
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(_) => break,
            Err(_) => {
                print!(".");
                std::io::stdout().flush()?;
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        }
    }
    println!("\nBridge running on {ngrok_url}\n");

    // Generate QR code
    let qr_payload = format!(r#"{{"urls":["{ngrok_url}"],"password":"{password}"}}"#);
    match crate::megacode_base::login_qr::render_unicode_qr(&qr_payload) {
        Ok(qr) => {
            for line in qr.lines() {
                println!("  {line}");
            }
            println!("\nScan with a compatible remote client, or enter manually:");
            println!("  URL:      {ngrok_url}");
            println!("  Password: {password}");
        }
        Err(e) => {
            eprintln!("QR failed: {e}");
            println!("\nConnect manually in a compatible remote client:");
            println!("  URL:      {ngrok_url}");
            println!("  Password: {password}");
        }
    }

    println!("\nPress Ctrl+C to stop.");
    child.wait().await?;
    Ok(())
}

fn generate_password() -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    (0..16)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}
