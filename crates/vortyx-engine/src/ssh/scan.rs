//! Generating the probe script and parsing its output for service discovery.
//!
//! The Quick Scan probe is one bash script that gathers as much information as
//! possible within a single SSH invocation. Its output is split by
//! section markers (`===VTX:SECTION===`), which makes parsing simple.

use std::collections::HashMap;

/// Produces the Quick Scan probe bash script.
///
/// The script executes several commands and separates their output with
/// section markers so it can be parsed in a structured way. Every command sends
/// stderr to /dev/null so that failures degrade gracefully.
pub fn build_scan_script() -> &'static str {
    r#"cat << 'VTX_PROBE_EOF' | bash
echo "===VTX:OS==="
cat /etc/os-release 2>/dev/null | head -5
echo "===VTX:SERVICES==="
systemctl list-units --type=service --state=running --no-pager --no-legend 2>/dev/null | awk '{print $1}' | head -50
echo "===VTX:DOCKER==="
docker ps --format '{{.ID}}\t{{.Names}}\t{{.Status}}\t{{.Image}}' 2>/dev/null | head -30
echo "===VTX:LISTEN==="
ss -tlnp 2>/dev/null | tail -n +2 | head -30
echo "===VTX:PROCESS==="
ps aux --sort=-%mem 2>/dev/null | head -15
VTX_PROBE_EOF
"#
}

/// The output of the probe script after parsing, grouped by section.
#[derive(Debug, Clone, Default)]
pub struct ScanOutput {
    sections: HashMap<String, String>,
}

impl ScanOutput {
    /// Splits the probe script output into sections.
    ///
    /// `===VTX:NAME===` markers mark the boundaries of each section.
    /// Gives `Ok` even when the input is empty or malformed (graceful degradation).
    ///
    /// # Errors
    /// An error is never returned — unrecognised or malformed output is silently skipped.
    pub fn from_text(output: &str) -> anyhow::Result<Self> {
        let mut sections = HashMap::new();
        let mut current_section: Option<String> = None;
        let mut current_content = String::new();

        for line in output.lines() {
            let trimmed = line.trim();

            // See whether this line is a section marker
            if trimmed.starts_with("===VTX:") && trimmed.ends_with("===") {
                // Store the preceding section, if there is one
                if let Some(section_name) = current_section.take() {
                    sections.insert(section_name, current_content.trim().to_string());
                    current_content.clear();
                }

                // Pull out the new section name (strip the markers)
                let section_name = trimmed
                    .strip_prefix("===VTX:")
                    .and_then(|s| s.strip_suffix("==="))
                    .unwrap_or("")
                    .to_string();

                current_section = Some(section_name);
            } else if current_section.is_some() {
                // Collect the content of the current section
                current_content.push_str(line);
                current_content.push('\n');
            }
        }

        // The final section must not be forgotten
        if let Some(section_name) = current_section {
            sections.insert(section_name, current_content.trim().to_string());
        }

        Ok(Self { sections })
    }

    /// Tells whether a given section exists and its content is not empty.
    pub fn contains(&self, name: &str) -> bool {
        self.sections
            .get(name)
            .map(|content| !content.is_empty())
            .unwrap_or(false)
    }

    /// Returns the content of a section, or None when it does not exist.
    pub fn section(&self, name: &str) -> Option<&str> {
        self.sections.get(name).map(|s| s.as_str())
    }

    /// Reads the OS information out of the OS section.
    ///
    /// Takes the OS name and version from the /etc/os-release format.
    /// Gives back a formatted string such as "Ubuntu 22.04 LTS" or "Debian GNU/Linux 11".
    pub fn os_summary(&self) -> Option<String> {
        let os_section = self.section("OS")?;

        let mut name: Option<String> = None;
        let mut version: Option<String> = None;
        let mut pretty_name: Option<String> = None;

        for line in os_section.lines() {
            let line = line.trim();

            // PRETTY_NAME is tried first (the most user-friendly one)
            if line.starts_with("PRETTY_NAME=") {
                pretty_name = value_after(line, "PRETTY_NAME=");
            } else if line.starts_with("NAME=") {
                name = value_after(line, "NAME=");
            } else if line.starts_with("VERSION=") {
                version = value_after(line, "VERSION=");
            }
        }

        // PRETTY_NAME is preferred when present
        if let Some(pretty) = pretty_name {
            return Some(pretty);
        }

        // If not, NAME and VERSION are combined
        match (name, version) {
            (Some(n), Some(v)) => Some(format!("{n} {v}")),
            (Some(n), None) => Some(n),
            _ => None,
        }
    }
}

/// Helper that pulls the value out of a line in os-release format.
/// Both quoted ("value") and unquoted (value) forms are supported.
fn value_after(line: &str, prefix: &str) -> Option<String> {
    let value = line.strip_prefix(prefix)?.trim();

    // Strip the enclosing quotes when they exist (" and ' are treated identically)
    if (value.starts_with('"') && value.ends_with('"')
        || value.starts_with('\'') && value.ends_with('\''))
        && value.len() >= 2
    {
        Some(value[1..value.len() - 1].to_string())
    } else {
        Some(value.to_string())
    }
}

// ---------------------------------------------------------------------------
// Test suite
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_parse_probe_empty_output() {
        let result = ScanOutput::from_text("").expect("should parse empty");
        assert!(result.sections.is_empty());
    }

    #[test]
    fn check_parse_probe_garbage_output() {
        let result = ScanOutput::from_text("random\ngarbage\ntext").expect("should parse garbage");
        assert!(result.sections.is_empty());
    }

    #[test]
    fn check_parse_probe_single_section() {
        let output = "===VTX:OS===\nUbuntu 22.04 LTS\n===VTX:SERVICES===\nsshd.service\n";
        let result = ScanOutput::from_text(output).expect("should parse");
        assert!(result.contains("OS"));
        assert!(result.contains("SERVICES"));
        assert_eq!(result.section("OS"), Some("Ubuntu 22.04 LTS"));
        assert_eq!(result.section("SERVICES"), Some("sshd.service"));
    }

    #[test]
    fn check_parse_probe_multiple_sections() {
        let output = r#"===VTX:OS===
NAME="Ubuntu"
VERSION="22.04 LTS"
===VTX:DOCKER===
abc123	nginx-proxy	Up 2 hours	nginx:latest
def456	db-master	Up 5 days	postgres:15
===VTX:LISTEN===
0.0.0.0:22	LISTEN
0.0.0.0:80	LISTEN
"#;
        let result = ScanOutput::from_text(output).expect("should parse");
        assert!(result.contains("OS"));
        assert!(result.contains("DOCKER"));
        assert!(result.contains("LISTEN"));

        let docker_section = result
            .section("DOCKER")
            .expect("docker section should exist");
        assert!(docker_section.contains("nginx-proxy"));
        assert!(docker_section.contains("postgres:15"));
    }

    #[test]
    fn check_parse_probe_with_empty_sections() {
        let output = "===VTX:OS===\nUbuntu\n===VTX:DOCKER===\n===VTX:SERVICES===\nsshd.service\n";
        let result = ScanOutput::from_text(output).expect("should parse");
        assert!(result.contains("OS"));
        assert!(!result.contains("DOCKER")); // A section with no content gives false
        assert!(result.contains("SERVICES"));
    }

    #[test]
    fn check_generate_quick_scan_script() {
        let script = build_scan_script();
        assert!(script.contains("===VTX:OS==="));
        assert!(script.contains("===VTX:SERVICES==="));
        assert!(script.contains("===VTX:DOCKER==="));
        assert!(script.contains("===VTX:LISTEN==="));
        assert!(script.contains("===VTX:PROCESS==="));
        assert!(script.contains("/etc/os-release"));
        assert!(script.contains("systemctl list-units"));
        assert!(script.contains("docker ps"));
    }
}
