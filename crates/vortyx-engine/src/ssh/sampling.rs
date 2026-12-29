//! Collecting and parsing metrics from remote servers.
//!
//! SSH commands are used to gather metrics, which are then parsed into typed
//! values. Every parser returns `Option<f32>` — none of them ever panics.
//! Output that is unknown or truncated yields `None`, and the UI
//! displays that as "N/A".
//!
//! Commands per OS family:
//! - CPU:    `top -bn1` (Linux) / `top -l 1 -n 0` (macOS) / `sysctl kern.cp_time` (FreeBSD)
//! - RAM:    `free -b` (Linux) / `vm_stat` + `sysctl hw.memsize` (macOS) / `sysctl` (FreeBSD)
//! - Disk:   `df -k /`
//! - Uptime: `uptime`
//! - Load:   `cat /proc/loadavg` (Linux), else the tail of `uptime`
//!
//! Thresholds for severity:
//!   Ok    < 60 %
//!   Warn  60–85 %
//!   Crit  > 85 %

use crate::notices::TopProcess;

// ---------------------------------------------------------------------------
// Helper for severity thresholds (used by the card renderer)
// ---------------------------------------------------------------------------

/// Severity level of a metric percentage. The UI assigns a colour to each level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Warn,
    Crit,
}

/// Gives the severity level that corresponds to a metric percentage.
pub fn classify(percent: f64) -> Severity {
    if percent < 60.0 {
        Severity::Ok
    } else if percent <= 85.0 {
        Severity::Warn
    } else {
        Severity::Crit
    }
}

// ---------------------------------------------------------------------------
// Parsers for CPU
// ---------------------------------------------------------------------------

/// Extracts the CPU idle percentage from Linux `top -bn1` output.
///
/// Supports the modern procps-ng format (`%Cpu(s): 2.3 us, ... 96.7 id`)
/// as well as the older one (`Cpu(s):  2.3%us, ... 96.7%id`).
/// The Alpine BusyBox format (`CPU:   4% usr   1% sys  94% idle`) is handled too.
///
/// The used percentage is returned as `100 - idle_percent`.
pub fn read_cpu_top(output: &str) -> Option<f64> {
    for line in output.lines() {
        let trimmed = line.trim();

        // Alpine BusyBox, e.g. "CPU:   4% usr   1% sys   0% nic  94% idle ..."
        if trimmed.starts_with("CPU:") {
            return read_cpu_busybox(trimmed);
        }

        // Modern procps-ng looks like: "%Cpu(s):  2.3 us,  0.7 sy,  0.0 ni, 96.7 id, ..."
        // Older format looks like: "Cpu(s):  2.3%us,  0.7%sy,  0.0%ni, 96.7%id, ..."
        let lower = trimmed.to_lowercase();
        if lower.starts_with("%cpu") || lower.starts_with("cpu(s)") {
            return read_cpu_linux_line(trimmed);
        }
    }
    None
}

fn read_cpu_busybox(line: &str) -> Option<f64> {
    // Line shape: "CPU:   4% usr   1% sys   0% nic  94% idle   0% io   0% irq   1% sirq"
    // Look for "idle" with a percentage right before it.
    let words: Vec<&str> = line.split_whitespace().collect();
    for i in 0..words.len().saturating_sub(1) {
        if words[i + 1] == "idle" {
            let pct_str = words[i].trim_end_matches('%');
            if let Ok(idle) = pct_str.parse::<f64>() {
                return Some((100.0 - idle).clamp(0.0, 100.0));
            }
        }
    }
    None
}

/// Turns a decimal comma into a decimal point.
///
/// Commands run under a pinned locale, yet this is only best-effort: a host
/// lacking `env`, or a wrapper that exports a locale again, can still hand the
/// parsers `99,1 id`. A comma is a radix point only when it sits between two digits —
/// all other commas separate fields and have to be preserved.
fn fix_decimal_commas(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let radix = c == ','
                && i > 0
                && chars[i - 1].is_ascii_digit()
                && chars.get(i + 1).is_some_and(char::is_ascii_digit);
            if radix { '.' } else { c }
        })
        .collect()
}

fn read_cpu_linux_line(line: &str) -> Option<f64> {
    let line = fix_decimal_commas(line);
    // Remove the leading label (all text up to and including the colon).
    let after_colon = line.split_once(':')?.1;

    // Locate the idle field — it comes before the "id" or "idle" token.
    // Fields are separated by commas: "  2.3 us,  0.7 sy, ..., 96.7 id, ..."
    // or, in the prefixed form, "%Cpu(s):  2.3 us,  0.7 sy,  0.0 ni, 96.7 id,  0.3 wa, ..."
    let fields: Vec<&str> = after_colon.split(',').collect();
    for field in fields {
        let field = field.trim();
        // A field has the form "96.7 id" or "96.7%id"
        let parts: Vec<&str> = field.splitn(2, [' ', '%']).collect();
        if parts.len() == 2 {
            let label = parts[1].trim().to_lowercase();
            if label == "id" || label == "idle" || label.starts_with("id,") {
                let val_str = parts[0].trim_end_matches('%');
                if let Ok(idle) = val_str.parse::<f64>() {
                    return Some((100.0 - idle).clamp(0.0, 100.0));
                }
            }
        }
    }
    None
}

/// Extracts CPU usage from macOS `top -l 1 -n 0` output.
///
/// Shape: `CPU usage: 3.17% user, 1.56% sys, 95.26% idle`
pub fn read_cpu_macos(output: &str) -> Option<f64> {
    for line in output.lines() {
        let lower = line.trim().to_lowercase();
        if lower.starts_with("cpu usage:") {
            let line = fix_decimal_commas(line);
            // Look up the "idle" value
            for part in line.split(',') {
                let part = part.trim();
                if part.to_lowercase().ends_with("idle") {
                    // "95.26% idle" → 95.26
                    let token = part.split_whitespace().next()?;
                    let idle: f64 = token.trim_end_matches('%').parse().ok()?;
                    return Some((100.0 - idle).clamp(0.0, 100.0));
                }
            }
        }
    }
    None
}

/// Extracts CPU usage from Linux `/proc/stat`.
///
/// Its first line: `cpu  user nice system idle iowait irq softirq steal guest guest_nice`
/// The result is (user+system+...) / total * 100.
pub fn read_cpu_proc_stat(output: &str) -> Option<f64> {
    let line = output.lines().next()?;
    let mut parts = line.split_whitespace();
    let label = parts.next()?;
    if !label.starts_with("cpu") {
        return None;
    }
    // fields in order: user nice system idle iowait irq softirq steal guest guest_nice
    let values: Vec<u64> = parts.filter_map(|s| s.parse().ok()).collect();
    if values.len() < 4 {
        return None;
    }
    let idle = values[3] + values.get(4).copied().unwrap_or(0); // idle plus iowait
    let total: u64 = values.iter().sum();
    if total == 0 {
        return None;
    }
    // f64 keeps precision for large counters (u64 values may go beyond the f32 range).
    Some(((total - idle) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

/// Extracts CPU usage from two FreeBSD `kern.cp_time` samples taken shortly apart.
///
/// Every line contains the cumulative ticks `user nice sys intr idle`. A single sample
/// yields just the average since boot, so the busy share is computed from the difference.
/// The counters are C `long`s and are printed signed: on a 32-bit kernel they go
/// negative and wrap around at 2^32.
pub fn read_cpu_cp_time(output: &str) -> Option<f64> {
    let mut samples = output.lines().filter_map(|line| {
        let ticks: Vec<i64> = line
            .split_whitespace()
            .map(|t| t.parse().ok())
            .collect::<Option<_>>()?;
        (ticks.len() == 5).then_some(ticks)
    });
    let (first, second) = (samples.next()?, samples.next()?);
    let delta: Vec<u64> = second
        .iter()
        .zip(&first)
        .map(|(now, then)| (now - then).rem_euclid(1 << 32) as u64)
        .collect();
    let total: u64 = delta.iter().sum();
    if total == 0 {
        return None;
    }
    Some(((total - delta[4]) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

// ---------------------------------------------------------------------------
// Parsers for RAM
// ---------------------------------------------------------------------------

/// Extracts RAM usage from Linux `free -b` output.
///
/// The `available` column is used if it exists (modern `free`); otherwise it falls
/// back on the `free` column (busybox / older `free`).
///
/// Computed as `(total - available) / total * 100`.
pub fn read_ram_free(output: &str) -> Option<f64> {
    // Ignore the header line and parse the "Mem:" line.
    let mem_line = output
        .lines()
        .find(|l| l.trim_start().starts_with("Mem:"))?;
    let fields: Vec<&str> = mem_line.split_whitespace().collect();
    // Modern layout (7 columns): Mem: total used free shared buff/cache available
    // Busybox layout (4 columns): Mem: total used free
    // f64 is used — RAM values are bytes (u64 range); f32 loses precision past 16 MiB.
    let total: f64 = fields.get(1)?.parse().ok()?;
    if total == 0.0 {
        return None;
    }
    if let Some(available_str) = fields.get(6) {
        // 7-column format: available is in column 6
        let available: f64 = available_str.parse().ok()?;
        Some(((total - available) / total * 100.0).clamp(0.0, 100.0))
    } else if let Some(free_str) = fields.get(3) {
        // 4-column busybox: free is in column 3
        let free: f64 = free_str.parse().ok()?;
        Some(((total - free) / total * 100.0).clamp(0.0, 100.0))
    } else {
        None
    }
}

/// Extracts RAM usage from macOS `vm_stat` + `sysctl hw.memsize` output.
///
/// `vm_stat_output` holds what `vm_stat` printed.
/// `memsize_output` holds what `sysctl hw.memsize` printed (e.g. `hw.memsize: 8589934592`).
pub fn read_ram_vmstat(vm_stat_output: &str, memsize_output: &str) -> Option<f64> {
    // Read the total memory from sysctl
    let total_bytes: f64 = memsize_output.split(':').nth(1)?.trim().parse().ok()?;
    if total_bytes == 0.0 {
        return None;
    }

    // Read the page size from vm_stat
    // (first line: "Mach Virtual Memory Statistics: (page size of 16384 bytes)")
    let page_size: f64 = vm_stat_output
        .lines()
        .next()
        .and_then(|l| {
            let idx = l.find("page size of")?;
            let rest = &l[idx + "page size of".len()..];
            rest.split_whitespace().next()?.parse().ok()
        })
        .unwrap_or(4096.0);

    // Add up free + speculative pages
    let mut free_pages: f64 = 0.0;
    let mut speculative_pages: f64 = 0.0;
    for line in vm_stat_output.lines() {
        if let Some(val) = read_vmstat_line(line, "Pages free:") {
            free_pages = val;
        } else if let Some(val) = read_vmstat_line(line, "Pages speculative:") {
            speculative_pages = val;
        }
    }
    let available_bytes = (free_pages + speculative_pages) * page_size;
    Some(((total_bytes - available_bytes) / total_bytes * 100.0).clamp(0.0, 100.0))
}

/// Extracts RAM usage from FreeBSD `sysctl` counters (`name: value` lines).
///
/// Free and inactive pages, the buffer cache, and the part of the ZFS ARC over its floor
/// are what the kernel returns without swapping — htop's split — hence they count as
/// available. Otherwise a ZFS host looks almost full, because the ARC is wired.
/// Computed as `(total - available) / total * 100`.
pub fn read_ram_sysctl(output: &str) -> Option<f64> {
    let value = |key: &str| -> Option<f64> {
        output.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim() == key {
                value.trim().parse().ok()
            } else {
                None
            }
        })
    };
    let total = value("vm.stats.vm.v_page_count")?;
    let page_size = value("hw.pagesize")?;
    if total == 0.0 || page_size == 0.0 {
        return None;
    }
    // Not present on a host that has no ZFS.
    let arc = value("kstat.zfs.misc.arcstats.size").unwrap_or(0.0)
        - value("kstat.zfs.misc.arcstats.c_min").unwrap_or(0.0);
    let available = value("vm.stats.vm.v_free_count")?
        + value("vm.stats.vm.v_inactive_count")?
        + (value("vfs.bufspace").unwrap_or(0.0) + arc.max(0.0)) / page_size;
    Some(((total - available) / total * 100.0).clamp(0.0, 100.0))
}

fn read_vmstat_line(line: &str, prefix: &str) -> Option<f64> {
    if line.trim_start().starts_with(prefix) {
        line.split(':')
            .nth(1)?
            .trim()
            .trim_end_matches('.')
            .parse()
            .ok()
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Parsers for disk
// ---------------------------------------------------------------------------

/// Extracts the disk usage of `/` from `df -k /` output.
///
/// Supports the Linux format (`Use%` column) and the macOS format (`Capacity` column).
/// The numeric percentage is returned as `f64`.
pub fn read_disk_df(output: &str) -> Option<f64> {
    // The percentage sits in a column named "Use%" or "Capacity".
    // Ignore the header and use the first data line.
    let mut lines = output.lines();
    let header = lines.next()?;
    let data_line = lines.next()?;

    let header_fields: Vec<&str> = header.split_whitespace().collect();
    let data_fields: Vec<&str> = data_line.split_whitespace().collect();

    // Get the position of Use% or Capacity within the header.
    let pct_col = header_fields.iter().position(|h| {
        *h == "Use%" || *h == "Capacity" || h.ends_with("Use%") || h.ends_with("Capacity")
    })?;

    let pct_str = data_fields.get(pct_col)?;
    let pct_str = pct_str.trim_end_matches('%');
    pct_str.parse::<f64>().ok().map(|p| p.clamp(0.0, 100.0))
}

// ---------------------------------------------------------------------------
// Parser for uptime
// ---------------------------------------------------------------------------

/// Pulls the human-readable uptime string out of `uptime` output.
///
/// Works for the Linux format (`14:23:45 up 2 days, 3:45, 2 users`) as well as the
/// macOS one (`14:23  up 2 days, 3:45, 2 users`).
/// The result is whatever follows "up" and precedes the next comma-delimited field
/// that does not resemble a time.
pub fn read_uptime(output: &str) -> Option<String> {
    let line = output.lines().next()?;
    // Locate "up " and keep everything up to "user" or the end of the meaningful part.
    let up_idx = line.to_lowercase().find(" up ")?;
    let after_up = line[up_idx + 4..].trim();

    // Uptime is all the text ahead of the user count ("N users" or "N user").
    // Split on ", " and keep parts until one containing "user" shows up.
    let mut parts: Vec<&str> = Vec::new();
    for part in after_up.split(", ") {
        if part.trim().contains("user") {
            break;
        }
        parts.push(part.trim());
    }

    let uptime_str = if parts.is_empty() {
        after_up.to_string()
    } else {
        parts.join(", ")
    };

    // When uptime includes days, drop the time portion (everything after "days")
    // As requested by the user: display only "251 days" without ", 1:13"
    if let Some(days_idx) = uptime_str.find(" days") {
        let end = days_idx + 5; // " days".len()
        Some(uptime_str[..end].to_string())
    } else if let Some(day_idx) = uptime_str.find(" day,") {
        let end = day_idx + 4; // " day".len()
        Some(uptime_str[..end].to_string())
    } else {
        // Short uptimes (hours/minutes) are kept unchanged
        Some(uptime_str)
    }
}

/// Pulls the load averages out of `cat /proc/loadavg` output.
///
/// Shape: `0.15 0.10 0.08 1/423 12345`
/// The first three space-separated values come back as a display string.
pub fn read_loadavg(output: &str) -> Option<String> {
    let line = output.lines().next()?;
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() >= 3 {
        Some(format!("{} {} {}", parts[0], parts[1], parts[2]))
    } else {
        None
    }
}

/// Pulls the load averages out of `uptime` output, for hosts lacking `/proc/loadavg`.
///
/// Linux and FreeBSD print `load_recipes average(s): 0.44, 0.49, 0.27`; macOS uses
/// only spaces between the values.
pub fn read_load_from_uptime(output: &str) -> Option<String> {
    let line = fix_decimal_commas(output.lines().next()?);
    let (_, tail) = line.split_once("load average")?;
    let values: Vec<&str> = tail
        .split_once(':')?
        .1
        .split([',', ' '])
        .filter(|v| !v.is_empty())
        .take(3)
        .collect();
    if values.len() == 3 && values.iter().all(|v| v.parse::<f64>().is_ok()) {
        Some(values.join(" "))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Parser for the process list
// ---------------------------------------------------------------------------

/// Extracts the top processes by CPU usage from `ps` output.
///
/// Lines are expected as `%CPU %MEM COMMAND`, already sorted by the remote `ps`. An
/// optional header line and any malformed line are skipped (their first two columns
/// are not numeric). It gives back up to 3 entries in input order, or `None` if empty.
pub fn read_top_processes(output: &str) -> Option<Vec<TopProcess>> {
    let mut procs: Vec<TopProcess> = Vec::new();
    for line in output.lines() {
        if procs.len() == 3 {
            break;
        }
        let mut fields = line.split_whitespace();
        let (Some(cpu_str), Some(mem_str)) = (fields.next(), fields.next()) else {
            continue;
        };
        // The first two columns have to be numeric — that is how the header row is skipped.
        // `ps` prints them using the server's locale, so a decimal comma is normalised
        // here as well; a token that is not numeric still fails to parse.
        let (Ok(cpu), Ok(mem)) = (
            fix_decimal_commas(cpu_str).parse::<f64>(),
            fix_decimal_commas(mem_str).parse::<f64>(),
        ) else {
            continue;
        };
        let name = fields.collect::<Vec<&str>>().join(" ");
        if name.is_empty() {
            continue;
        }
        procs.push(TopProcess {
            name,
            cpu_percent: cpu,
            mem_percent: mem,
        });
    }
    if procs.is_empty() { None } else { Some(procs) }
}

// ---------------------------------------------------------------------------
// Test section
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ---- Cpu ----

    #[test]
    fn check_cpu_top_ubuntu_procps_ng() {
        let out = "%Cpu(s):  2.3 us,  0.7 sy,  0.0 ni, 96.7 id,  0.3 wa,  0.0 hi,  0.0 si,  0.0 st";
        let result = read_cpu_top(out).expect("should parse");
        assert!((result - 3.3).abs() < 0.1, "got {result}");
    }

    #[test]
    fn check_cpu_top_centos_old_format() {
        let out = "Cpu(s):  2.3%us,  0.7%sy,  0.0%ni, 96.7%id,  0.3%wa,  0.0%hi,  0.0%si,  0.0%st";
        let result = read_cpu_top(out).expect("should parse");
        assert!((result - 3.3).abs() < 0.1, "got {result}");
    }

    #[test]
    fn check_cpu_top_alpine_busybox() {
        let out = "CPU:   4% usr   1% sys   0% nic  94% idle   0% io   0% irq   1% sirq";
        let result = read_cpu_top(out).expect("should parse");
        assert!((result - 6.0).abs() < 0.1, "got {result}");
    }

    #[test]
    fn check_cpu_top_macos() {
        let out = "CPU usage: 3.17% user, 1.56% sys, 95.26% idle";
        let result = read_cpu_macos(out).expect("should parse");
        assert!((result - 4.74).abs() < 0.1, "got {result}");
    }

    #[test]
    fn check_cpu_top_macos_full_output() {
        let out = "Processes: 412 total, 2 running, 410 sleeping, 2178 threads\n\
                   2024/01/15 14:23:05\n\
                   Load Avg: 1.52, 1.74, 1.89\n\
                   CPU usage: 5.71% user, 2.57% sys, 91.71% idle\n\
                   SharedLibs: 438M resident, 108M data, 24M linkedit.";
        let result = read_cpu_macos(out).expect("should parse");
        assert!((result - 8.29).abs() < 0.1, "got {result}");
    }

    #[test]
    fn check_cpu_proc_stat() {
        // Line: cpu  74608 2520 24433 1117073 6176 4054 0 0 0 0
        let out = "cpu  74608 2520 24433 1117073 6176 4054 0 0 0 0";
        let result = read_cpu_proc_stat(out).expect("should parse");
        assert!(result > 0.0 && result < 100.0, "got {result}");
    }

    #[test]
    fn check_cpu_cp_time_freebsd_takes_the_delta() {
        // FreeBSD 14.5, idle: a lone sample would show 4.4 % (since boot).
        let out = "3235 2 4258 45 162316\n3237 2 4259 45 162586\n";
        let result = read_cpu_cp_time(out).expect("should parse");
        assert!((result - 1.1).abs() < 0.05, "got {result}");
    }

    #[test]
    fn check_cpu_cp_time_freebsd_one_of_two_cores_busy() {
        // `yes` running on one of two cores; top showed 50.0 % idle.
        let out = "8513 2 5182 52 187738\n8621 2 5204 52 187866\n";
        let result = read_cpu_cp_time(out).expect("should parse");
        assert!((result - 50.4).abs() < 0.05, "got {result}");
    }

    #[test]
    fn check_cpu_cp_time_32_bit_counters_wrap() {
        // A 32-bit kernel prints signed counters; here idle went past 2^31.
        let out = "8513 2 5182 52 2147483600\n8621 2 5204 52 -2147483568\n";
        let result = read_cpu_cp_time(out).expect("should parse");
        assert!((result - 50.4).abs() < 0.05, "got {result}");
    }

    #[test]
    fn check_cpu_cp_time_rejects_one_sample_or_other_shapes() {
        assert!(read_cpu_cp_time("3235 2 4258 45 162316\n").is_none());
        assert!(read_cpu_cp_time("3235 2 4258 45 162316\n3235 2 4258 45 162316\n").is_none());
        // OpenBSD has six comma-separated states, unlike FreeBSD's five.
        assert!(read_cpu_cp_time("1,0,2,0,0,9\n2,0,3,0,0,19\n").is_none());
    }

    #[test]
    fn check_cpu_empty_returns_none() {
        assert!(read_cpu_top("").is_none());
        assert!(read_cpu_macos("").is_none());
        assert!(read_cpu_proc_stat("").is_none());
        assert!(read_cpu_cp_time("").is_none());
    }

    #[test]
    fn check_cpu_unrecognized_returns_none() {
        assert!(read_cpu_top("no cpu info here").is_none());
    }

    // ---- Ram ----

    #[test]
    fn check_ram_free_modern_7col() {
        // free -b output that has the available column
        let out = "              total        used        free      shared  buff/cache   available\n\
                   Mem:    8192000000  3145728000   512000000   134217728  4534272000  4915200000\n\
                   Swap:   2147483648           0  2147483648";
        let result = read_ram_free(out).expect("should parse");
        // Computation: (8192000000 - 4915200000) / 8192000000 * 100 ≈ 39.99
        assert!((result - 40.0).abs() < 1.0, "got {result}");
    }

    #[test]
    fn check_ram_free_busybox_4col() {
        // free output from Alpine / busybox (without buff/cache or available)
        let out = "              total        used        free\n\
                   Mem:       1018736      524288      494448";
        let result = read_ram_free(out).expect("should parse");
        // Computation: (1018736 - 494448) / 1018736 ≈ 51.5
        assert!((result - 51.5).abs() < 1.0, "got {result}");
    }

    #[test]
    fn check_ram_empty_returns_none() {
        assert!(read_ram_free("").is_none());
        assert!(read_ram_vmstat("", "").is_none());
        assert!(read_ram_sysctl("").is_none());
    }

    #[test]
    fn check_ram_sysctl_freebsd_ufs() {
        // FreeBSD 14.5 lacking ZFS: kstat names that are unknown print nothing.
        let out = "hw.pagesize: 4096\n\
                   vm.stats.vm.v_page_count: 504349\n\
                   vm.stats.vm.v_free_count: 475781\n\
                   vm.stats.vm.v_inactive_count: 489\n\
                   vfs.bufspace: 20492800\n";
        let result = read_ram_sysctl(out).expect("should parse");
        // Computation: (504349 - 475781 - 489 - 5003) / 504349
        assert!((result - 4.58).abs() < 0.01, "got {result}");
    }

    #[test]
    fn check_ram_sysctl_freebsd_counts_the_arc_above_its_floor_as_available() {
        // A FreeBSD 14.5 host with a 518M ARC; `top` reports 11M Active, 329M Inact,
        // 863M Wired, 201M Buf and 767M Free.
        let out = "hw.pagesize: 4096\n\
                   vm.stats.vm.v_page_count: 504349\n\
                   vm.stats.vm.v_free_count: 196859\n\
                   vm.stats.vm.v_inactive_count: 84151\n\
                   vfs.bufspace: 210890752\n\
                   kstat.zfs.misc.arcstats.size: 543477304\n\
                   kstat.zfs.misc.arcstats.c_min: 66203136\n";
        let result = read_ram_sysctl(out).expect("should parse");
        assert!((result - 10.97).abs() < 0.01, "got {result}");
    }

    #[test]
    fn check_ram_sysctl_needs_the_page_counters() {
        assert!(read_ram_sysctl("hw.pagesize: 4096\nvm.stats.vm.v_page_count: 504349\n").is_none());
        // OpenBSD provides the page size, but not FreeBSD's vm.stats tree.
        assert!(read_ram_sysctl("hw.pagesize: 4096\nhw.physmem: 2147483648\n").is_none());
    }

    #[test]
    fn check_ram_vmstat_macos() {
        let vm_stat = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
                       Pages free:                               23456.\n\
                       Pages active:                           456789.\n\
                       Pages inactive:                         123456.\n\
                       Pages speculative:                        12345.\n\
                       Pages throttled:                              0.\n\
                       Pages wired down:                        98765.\n";
        let memsize = "hw.memsize: 17179869184";
        let result = read_ram_vmstat(vm_stat, memsize).expect("should parse");
        assert!(result > 0.0 && result <= 100.0, "got {result}");
    }

    // ---- Storage ----

    #[test]
    fn check_disk_df_linux() {
        let out = "Filesystem     1K-blocks    Used Available Use% Mounted on\n\
                   /dev/sda1       51475068 9000000  39841436  19% /";
        let result = read_disk_df(out).expect("should parse");
        assert!((result - 19.0).abs() < 0.1, "got {result}");
    }

    #[test]
    fn check_disk_df_macos() {
        let out = "Filesystem   1024-blocks      Used Available Capacity iused ifree %iused  Mounted on\n\
                   /dev/disk3s5   994662584 516879368 400765064    57% 5488234 4293478045    0%   /";
        let result = read_disk_df(out).expect("should parse");
        assert!((result - 57.0).abs() < 0.1, "got {result}");
    }

    #[test]
    fn check_disk_df_100pct() {
        let out = "Filesystem     1K-blocks    Used Available Use% Mounted on\n\
                   /dev/sda1       51475068 51475068          0 100% /";
        let result = read_disk_df(out).expect("should parse");
        assert!((result - 100.0).abs() < 0.1, "got {result}");
    }

    #[test]
    fn check_disk_empty_returns_none() {
        assert!(read_disk_df("").is_none());
        assert!(read_disk_df("only header\n").is_none());
    }

    // ---- Uptime section ----

    #[test]
    fn check_uptime_linux_days() {
        let out = " 14:23:45 up 2 days,  3:45,  2 users,  load average: 0.15, 0.10, 0.08";
        let result = read_uptime(out).expect("should parse");
        // If uptime has days, show just the days portion (user request: nothing after days)
        assert_eq!(result, "2 days", "expected '2 days' only, got: {result}");
    }

    #[test]
    fn check_uptime_linux_hours() {
        let out = " 10:00:00 up  3:45,  1 user,  load average: 0.00, 0.01, 0.05";
        let result = read_uptime(out).expect("should parse");
        assert!(result.contains("3:45"), "missing '3:45': {result}");
    }

    #[test]
    fn check_uptime_empty_returns_none() {
        assert!(read_uptime("").is_none());
    }

    // ---- Load averages ----

    #[test]
    fn check_loadavg() {
        let out = "0.15 0.10 0.08 1/423 12345\n";
        let result = read_loadavg(out).expect("should parse");
        assert_eq!(result, "0.15 0.10 0.08");
    }

    #[test]
    fn check_loadavg_uptime() {
        let freebsd = " 6:29AM  up 11 mins, 1 user, load averages: 0.35, 0.38, 0.27";
        assert_eq!(
            read_load_from_uptime(freebsd).as_deref(),
            Some("0.35 0.38 0.27")
        );
        let linux = " 14:23:45 up 2 days,  3:45,  2 users,  load average: 0.15, 0.10, 0.08";
        assert_eq!(
            read_load_from_uptime(linux).as_deref(),
            Some("0.15 0.10 0.08")
        );
        let macos = "14:23  up 2 days,  3:45, 2 users, load averages: 1.52 1.74 1.89";
        assert_eq!(
            read_load_from_uptime(macos).as_deref(),
            Some("1.52 1.74 1.89")
        );
        let comma = " 14:23:45 up 2 days,  2 users,  load average: 0,15, 0,10, 0,08";
        assert_eq!(
            read_load_from_uptime(comma).as_deref(),
            Some("0.15 0.10 0.08")
        );
        assert!(read_load_from_uptime("").is_none());
        assert!(read_load_from_uptime(" 6:29AM  up 11 mins, 1 user").is_none());
    }

    // ---- Busiest processes ----

    #[test]
    fn check_top_processes_linux() {
        let out = "%CPU %MEM COMMAND\n\
                   12.3  4.5 firefox\n\
                    8.1  2.0 node\n\
                    3.0  1.1 sshd";
        let procs = read_top_processes(out).expect("should parse");
        assert_eq!(procs.len(), 3);
        assert_eq!(procs[0].name, "firefox");
        assert!((procs[0].cpu_percent - 12.3).abs() < 0.01);
        assert!((procs[0].mem_percent - 4.5).abs() < 0.01);
        assert_eq!(procs[2].name, "sshd");
    }

    #[test]
    fn check_top_processes_macos_header() {
        let out = "%CPU %MEM COMM\n  5.0  3.2 WindowServer";
        let procs = read_top_processes(out).expect("should parse");
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].name, "WindowServer");
    }

    #[test]
    fn check_top_processes_command_with_spaces() {
        let out = "%CPU %MEM COMMAND\n 2.5  9.0 postgres: writer process";
        let procs = read_top_processes(out).expect("should parse");
        assert_eq!(procs[0].name, "postgres: writer process");
    }

    #[test]
    fn check_top_processes_skips_malformed_lines() {
        let out = "%CPU %MEM COMMAND\n\
                   garbage line\n\
                   10.0  1.0 redis\n\
                   \n\
                   only-one-field";
        let procs = read_top_processes(out).expect("should parse");
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].name, "redis");
    }

    #[test]
    fn check_top_processes_caps_at_three() {
        let out = "%CPU %MEM COMMAND\n\
                   5.0 1.0 a\n4.0 1.0 b\n3.0 1.0 c\n2.0 1.0 d\n1.0 1.0 e";
        let procs = read_top_processes(out).expect("should parse");
        assert_eq!(procs.len(), 3);
        assert_eq!(procs[2].name, "c");
    }

    #[test]
    fn check_top_processes_no_header() {
        // The collector now omits the `ps` header, so all lines are data.
        let out = "12.3  4.5 firefox\n 3.0  1.1 sshd";
        let procs = read_top_processes(out).expect("should parse");
        assert_eq!(procs.len(), 2);
        assert_eq!(procs[0].name, "firefox");
        assert_eq!(procs[1].name, "sshd");
    }

    #[test]
    fn check_top_processes_freebsd() {
        // Sample from FreeBSD 14.5 `ps -Ac -o pid= ... -r` after the collector's awk filter.
        let out = "0.4 0.4 sshd\n0.1 0.0 intr\n0.0 0.1 kernel\n";
        let procs = read_top_processes(out).expect("should parse");
        assert_eq!(procs.len(), 3);
        assert_eq!(procs[0].name, "sshd");
        assert!((procs[0].cpu_percent - 0.4).abs() < 0.01);
    }

    #[test]
    fn check_top_processes_empty_returns_none() {
        assert!(read_top_processes("").is_none());
        assert!(read_top_processes("%CPU %MEM COMMAND\n").is_none());
    }

    // ---- Level of threshold ----

    #[test]
    fn check_threshold_level() {
        assert_eq!(classify(0.0), Severity::Ok);
        assert_eq!(classify(59.9), Severity::Ok);
        assert_eq!(classify(60.0), Severity::Warn);
        assert_eq!(classify(85.0), Severity::Warn);
        assert_eq!(classify(85.1), Severity::Crit);
        assert_eq!(classify(100.0), Severity::Crit);
    }
}
