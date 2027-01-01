use cove_sidecar::{lookup, render, Format};
use std::{
    io::{self, Write},
    path::Path,
};

const USAGE:&str="cove-id <Cove ID> [--meta | --tail N | --json]\ncove-id --agent <Agent> <Session ID> [--meta | --tail N | --json]\n默认输出完整 Markdown 对话。--meta 只读标识和基本信息，--tail N 读取末尾 N 条，--json 输出保存的消息和元数据。";

fn run(args: &[String]) -> Result<String, String> {
    let (agent, id, rest) = match args {
        [help] if matches!(help.as_str(), "-h" | "--help") => return Ok(USAGE.into()),
        [flag, name, id, rest @ ..] if flag == "--agent" => (Some(name.as_str()), id, rest),
        [id, rest @ ..] if !id.starts_with('-') => (None, id, rest),
        _ => return Err(USAGE.into()),
    };
    let (format, tail) = match rest {
        [] => (Format::Markdown, None),
        [flag] if flag == "--meta" => (Format::Meta, None),
        [flag] if flag == "--json" => (Format::Json, None),
        [flag, count] if flag == "--tail" => (
            Format::Markdown,
            Some(
                count
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("条数须为正整数。")?,
            ),
        ),
        _ => return Err(USAGE.into()),
    };
    let config = std::env::var_os("COVE_HISTORY_CONFIG").unwrap_or_else(|| "demo/cove.json".into());
    let (item, doc) = lookup(Path::new(&config), id, agent)?;
    render(&item, doc, format, tail)
}

fn main() {
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(result) => {
            if let Err(e) = writeln!(io::stdout().lock(), "{result}") {
                if e.kind() != io::ErrorKind::BrokenPipe {
                    eprintln!("{e}");
                    std::process::exit(1)
                }
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}
