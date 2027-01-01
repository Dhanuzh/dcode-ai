//! `dcode-ai github-bot`: writes the workflow that answers `/dcode …`
//! comments on GitHub issues and pull requests.

use std::path::{Path, PathBuf};

const WORKFLOW: &str = include_str!("github_bot.yml");
const FILE: &str = ".github/workflows/dcode-ai.yml";

fn workflow() -> String {
    WORKFLOW.replace("__VERSION__", env!("CARGO_PKG_VERSION"))
}

fn write(root: &Path, force: bool) -> Result<PathBuf, String> {
    let path = root.join(FILE);
    if path.exists() && !force {
        return Err(format!("{FILE} is already there (--force replaces it)"));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, workflow()).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn run(workspace: &Path, force: bool) -> anyhow::Result<()> {
    let root = std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(workspace)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .ok_or_else(|| anyhow::anyhow!("not in a git repository"))?;
    write(&root, force).map_err(anyhow::Error::msg)?;
    println!(
        "Wrote {FILE}.

1. Give it a model. A GitHub token of an account with Copilot:
     gh secret set COPILOT_GITHUB_TOKEN
   (or OpenRouter: see the comment in the file)
2. Let it open pull requests: on GitHub, Settings → Actions → General →
   \"Allow GitHub Actions to create and approve pull requests\".
3. Commit the file to the default branch.

Then comment on an issue:  /dcode fix this and add a test

Only people with write access can start it, and each run stops at $2. It reads
the issue it is asked on, which anyone may have written: look at it first."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_workflow_is_valid_and_written_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(dir.path(), false).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("__VERSION__"));
        let yaml: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        let steps = yaml["jobs"]["answer"]["steps"].as_sequence().unwrap();
        assert_eq!(steps.len(), 5);
        // The step that runs the agent never gets the token that can push.
        assert!(yaml["jobs"]["answer"]["env"]["GH_TOKEN"].is_null());
        assert!(steps[3]["uses"].as_str().unwrap().contains("dcode-ai@v"));
        assert!(
            !serde_yaml::to_string(&steps[3])
                .unwrap()
                .contains("github.token")
        );
        // Text from GitHub reaches the shell through `env:` only.
        for run in text.split("run: |").skip(1) {
            let script = run.split("\n      - ").next().unwrap();
            assert!(!script.contains("${{"), "{script}");
        }
        assert!(write(dir.path(), false).is_err());
        assert!(write(dir.path(), true).is_ok());
    }
}
