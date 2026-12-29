// Simple ANSI syntax highlighter meant for plain terminal output (logs, IPs, URLs, HTTP).
// Every ANSI escape sequence already present is left untouched.

// eslint-disable-next-line no-control-regex
const ESC_SEQUENCE = /\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])/g;

const COLOR_TOKEN =
  /(https?:\/\/[^\s"'<>]+)|\b(ERROR|ERR|CRITICAL|FATAL|FAILED|FAIL|401|403|404|500|502|503)\b|\b(WARN|WARNING|DEPRECATED)\b|\b(INFO|SUCCESS|OK|200|201|204)\b|\b(GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS)\b|\b((?:\d{1,3}\.){3}\d{1,3})\b/g;

function colorizePlain(segment: string): string {
  return segment.replace(COLOR_TOKEN, (match, url, err, warn, info, method, ip) => {
    if (url) return `\x1b[94m${match}\x1b[39m`;
    if (err) return `\x1b[91m${match}\x1b[39m`;
    if (warn) return `\x1b[93m${match}\x1b[39m`;
    if (info) return `\x1b[96m${match}\x1b[39m`;
    if (method) return `\x1b[33m${match}\x1b[39m`;
    if (ip) return `\x1b[95m${match}\x1b[39m`;
    return match;
  });
}

export function colorizeOutput(text: string): string {
  if (!text) return text;
  let out = '';
  let lastIndex = 0;
  ESC_SEQUENCE.lastIndex = 0;

  let m: RegExpExecArray | null;
  while ((m = ESC_SEQUENCE.exec(text)) !== null) {
    if (m.index > lastIndex) {
      out += colorizePlain(text.slice(lastIndex, m.index));
    }
    out += m[0];
    lastIndex = ESC_SEQUENCE.lastIndex;
  }

  if (lastIndex < text.length) {
    out += colorizePlain(text.slice(lastIndex));
  }
  return out;
}
