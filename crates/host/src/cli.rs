/// Shared by the standalone binary and the plugin's host subcommand.
pub fn host_cli(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    match args.first().map(String::as_str) {
        Some("desktops") if args.len() == 1 => {
            for name in crate::desktop_names() {
                println!("{name}");
            }
            Ok(())
        }
        Some("run" | "managed") | None => {
            let name = match args.get(1..).unwrap_or_default() {
                [] => None,
                [flag] if flag == "--fake" => Some("fake"),
                [flag, name] if flag == "--desktop" => Some(name.as_str()),
                _ => return Err("usage: host run [--desktop NAME | --fake]".into()),
            };
            crate::run_session(name, args.first().is_some_and(|command| command == "managed")).map_err(std::io::Error::other)?;
            Ok(())
        }
        Some(other) => Err(format!("unknown host command {other}").into()),
    }
}