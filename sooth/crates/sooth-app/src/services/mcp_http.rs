#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

pub fn binary_path() -> PathBuf {
    let name = format!("sooth-mcp{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(&name)))
        .filter(|path| path.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

#[derive(Default)]
pub struct McpHttp {
    child: Option<Child>,
    vault: Option<PathBuf>,
}

impl McpHttp {
    pub fn running(&mut self) -> bool {
        match self.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => true,
            Some(_) => {
                self.child = None;
                false
            }
            None => false,
        }
    }

    pub fn ensure(&mut self, enabled: bool, port: &str, vault: Option<&std::path::Path>) -> Result<(), String> {
        let wanted = vault.map(|v| v.to_path_buf());
        if !enabled || wanted.is_none() {
            self.stop();
            return Ok(());
        }
        if self.running() && self.vault == wanted {
            return Ok(());
        }
        self.stop();
        let mut command = Command::new(binary_path());
        command
            .args(["--http", &format!("127.0.0.1:{port}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(vault) = &wanted {
            command.arg("--vault").arg(vault);
        }
        #[cfg(target_os = "linux")]
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let child = command
            .spawn()
            .map_err(|e| format!("não foi possível iniciar o sooth-mcp: {e}"))?;
        self.child = Some(child);
        self.vault = wanted;
        std::thread::sleep(std::time::Duration::from_millis(150));
        if self.running() {
            Ok(())
        } else {
            Err(format!("o sooth-mcp encerrou; a porta {port} pode estar em uso"))
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.vault = None;
    }
}

impl Drop for McpHttp {
    fn drop(&mut self) {
        self.stop();
    }
}
