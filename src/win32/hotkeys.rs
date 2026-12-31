/// Launch a local command, folder, or URL via ShellExecute/Command.
pub fn launch_target(target: &str, args: &str) -> Result<(), String> {
    let t = target.trim();
    if t.is_empty() {
        return Err("Empty target".into());
    }
    if t.starts_with("http://") || t.starts_with("https://") {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", t])
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let mut cmd = std::process::Command::new(t);
    if !args.trim().is_empty() {
        cmd.args(args.split_whitespace());
    }
    cmd.spawn().map_err(|e| e.to_string())?;
    Ok(())
}
