use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

#[derive(Debug)]
pub struct CmdOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub fn run(program: &str, args: &[&str], timeout: Duration) -> Result<CmdOutput, String> {
    let mut command = Command::new(program);
    command.args(args);
    run_command(command, timeout, None)
}

pub fn run_owned(program: &str, args: &[String], timeout: Duration) -> Result<CmdOutput, String> {
    let mut command = Command::new(program);
    command.args(args);
    run_command(command, timeout, None)
}

pub fn run_input(
    program: &str,
    args: &[&str],
    input: &str,
    timeout: Duration,
) -> Result<CmdOutput, String> {
    let mut command = Command::new(program);
    command.args(args);
    run_command(command, timeout, Some(input.as_bytes().to_vec()))
}

fn run_command(
    mut command: Command,
    timeout: Duration,
    input: Option<Vec<u8>>,
) -> Result<CmdOutput, String> {
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let output = run_timeout(command, timeout, input)?;
    Ok(CmdOutput {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn run_timeout(
    mut command: Command,
    timeout: Duration,
    input: Option<Vec<u8>>,
) -> Result<Output, String> {
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().ok_or("command stdin was not captured")?;
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(&input);
        });
    }
    let mut stdout = child
        .stdout
        .take()
        .ok_or("command stdout was not captured")?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or("command stderr was not captured")?;
    let stdout_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).map(|_| bytes)
    });
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let status = child.wait().map_err(|error| error.to_string())?;
                let stdout = stdout_reader
                    .join()
                    .map_err(|_| "stdout reader panicked")?
                    .map_err(|error| error.to_string())?;
                let stderr = stderr_reader
                    .join()
                    .map_err(|_| "stderr reader panicked")?
                    .map_err(|error| error.to_string())?;
                return Ok(Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            Ok(None) if start.elapsed() <= timeout => std::thread::sleep(Duration::from_millis(40)),
            Ok(None) => {
                kill_process_group(&mut child);
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err("command timed out".into());
            }
            Err(error) => {
                kill_process_group(&mut child);
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(error.to_string());
            }
        }
    }
}

fn kill_process_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        let _ = libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
}

pub fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| executable(candidate))
        .map(|candidate| candidate.to_string_lossy().into_owned())
}

fn executable(path: &std::path::Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        fs_mode(path) & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(unix)]
fn fs_mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|metadata| metadata.permissions().mode())
        .unwrap_or(0)
}

pub fn home_path(parts: &[&str]) -> std::path::PathBuf {
    let mut path = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    for part in parts {
        path.push(part);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_is_reported() {
        let err = run("sleep", &["1"], Duration::from_millis(10)).unwrap_err();
        assert_eq!(err, "command timed out");
    }

    #[test]
    fn input_is_sent_only_to_child_stdin() {
        let result = run_input("cat", &[], "private\n", Duration::from_secs(2)).unwrap();
        assert!(result.success);
        assert_eq!(result.stdout, "private\n");
    }
}
