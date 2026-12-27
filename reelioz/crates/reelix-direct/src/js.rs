//! The JavaScript engine compiled into this program, offered to yt-dlp in the place of an external one.
//!
//! yt-dlp needs an engine to solve YouTube's player challenges. It knows how to call the QuickJS command
//! line, so the desktop app answers the two calls yt-dlp makes: `--help`, for the version, and
//! `--script FILE`. The engine is the real QuickJS-ng. A script gets no files, network or programs: only
//! the language and `console`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::function::Rest;
use rquickjs::{CatchResultExt, Coerced, Context, Ctx, Function, Object, Runtime};

/// The QuickJS-ng inside rquickjs. yt-dlp decides by it whether the engine is recent enough.
const VERSION: &str = "0.18.0";
/// A script still running after this long is stopped. YouTube's player takes about 30 s, more on a busy computer.
const LIMIT: Duration = Duration::from_secs(300);
const MEMORY: usize = 1024 * 1024 * 1024;
/// The player's code nests deeply; the engine stops with an error before the thread's stack ends. rquickjs
/// takes anything above 16 MiB as no limit at all.
const STACK: usize = 16 * 1024 * 1024;

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Tells yt-dlp to call `program` for JavaScript. That program must begin with [`answer`].
pub fn offer(program: PathBuf) {
    let _ = PROGRAM.set(program);
}

pub(crate) fn program() -> Option<&'static Path> {
    PROGRAM.get().map(PathBuf::as_path)
}

/// Answers a call made by yt-dlp. `None` when `args` (without the program name) are not such a call.
pub fn answer(args: &[String]) -> Option<ExitCode> {
    match args {
        [flag] if flag == "--help" => {
            let _ = writeln!(std::io::stdout(), "QuickJS-ng version {VERSION}");
            Some(ExitCode::SUCCESS)
        }
        [flag, file] if flag == "--script" => Some(match run_file(Path::new(file)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "{e}");
                ExitCode::FAILURE
            }
        }),
        _ => None,
    }
}

fn run_file(file: &Path) -> Result<(), String> {
    let code = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let out = run(code, LIMIT)?;

    let mut stdout = std::io::stdout().lock();
    stdout.write_all(out.as_bytes()).and_then(|()| stdout.flush()).map_err(|e| e.to_string())
}

/// Runs `code` and returns what it wrote with `console.log`.
fn run(code: Vec<u8>, limit: Duration) -> Result<String, String> {
    // The engine may use STACK, far more than an ordinary thread has.
    std::thread::Builder::new()
        .stack_size(STACK * 4)
        .spawn(move || evaluate(code, limit))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "the JavaScript engine stopped".to_owned())?
}

fn evaluate(code: Vec<u8>, limit: Duration) -> Result<String, String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(STACK);
    let start = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || start.elapsed() > limit)));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    let out = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let sink = out.clone();
    context.with(|ctx: Ctx<'_>| {
        let script = || -> rquickjs::Result<()> {
            let log = Function::new(ctx.clone(), move |parts: Rest<Coerced<String>>| {
                let line: Vec<_> = parts.0.into_iter().map(|p| p.0).collect();
                let mut sink = sink.borrow_mut();
                sink.push_str(&line.join(" "));
                sink.push('\n');
            })?;
            let console = Object::new(ctx.clone())?;
            console.set("log", log)?;
            ctx.globals().set("console", console)?;
            let mut options = EvalOptions::default();
            options.strict = false;
            ctx.eval_with_options::<(), _>(code, options)
        };
        script().catch(&ctx).map_err(|e| e.to_string())?;
        ctx.drain_jobs().map_err(|e| e.to_string())
    })?;
    let text = out.borrow().clone();
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn js(code: &str) -> Result<String, String> {
        run(code.into(), Duration::from_secs(10))
    }

    #[test]
    fn a_script_writes_with_console_log_and_may_leave_variables_undeclared() {
        assert_eq!(js("x = 1; console.log(JSON.stringify({a: x + 1}), 'é')").unwrap(), "{\"a\":2} é\n");
        assert_eq!(js("Promise.resolve().then(() => console.log('later'))").unwrap(), "later\n");
    }

    #[test]
    fn a_failure_says_why() {
        assert!(js("throw new Error('no player')").unwrap_err().contains("no player"));
        assert!(js("function f() { f() } f()").is_err());
    }

    #[test]
    fn an_endless_script_is_stopped() {
        assert!(run("for (;;) {}".into(), Duration::from_millis(100)).is_err());
    }

    #[test]
    fn a_script_reaches_nothing_outside_the_language() {
        let names = "['require', 'process', 'fetch', 'std', 'os', 'XMLHttpRequest']";
        assert_eq!(js(&format!("console.log({names}.filter(n => n in globalThis).length)")).unwrap(), "0\n");
    }

    #[test]
    fn only_the_calls_yt_dlp_makes_are_answered() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(answer(&args(&[])).is_none());
        assert!(answer(&args(&["--data-dir", "D:\\r"])).is_none());
        assert!(answer(&args(&["--script"])).is_none());
    }
}
