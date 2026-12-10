use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Point;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};

const ROWS: u16 = 24;
const COLS: u16 = 100;
const SIDEBAR: usize = 19;
const PATIENCE: Duration = Duration::from_secs(20);

const CTRL_G: &str = "\u{7}";
const CTRL_U: &str = "\u{15}";

const WHEEL_UP_IN_SIDEBAR: &str = "\u{1b}[<64;5;5M";
const WHEEL_UP_IN_SESSION: &str = "\u{1b}[<64;50;10M";

#[test]
fn the_directory_we_start_in_opens_without_being_registered() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);

    muxlo.wait_for("notes");
    muxlo.wait_for("TABS");

    assert!(muxlo.screen().contains("> notes"));
    assert!(!yard.projects().contains("notes"));
}

#[test]
fn a_registered_project_sits_beside_the_one_we_opened() {
    let yard = Yard::new();
    let web = yard.directory("web");
    let notes = yard.directory("notes");
    yard.register(&web);

    let mut muxlo = yard.open(&notes);

    muxlo.wait_for("> notes");

    let screen = muxlo.screen();

    assert!(screen.contains("web"), "{screen}");
    assert!(screen.contains("> notes"), "{screen}");
}

#[test]
fn a_shortened_command_completes_its_argument() {
    let yard = Yard::new();
    let notes = yard.directory("notes");
    yard.directory("notebook");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send(CTRL_G);
    muxlo.send(&format!(":o {}/note", yard.root.display()));
    muxlo.send("\t");

    muxlo.wait_for("notebook/");
}

#[test]
fn the_arrows_bring_back_a_command_we_ran() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send(CTRL_G);
    muxlo.send(":project notes\r");
    muxlo.send(":");
    muxlo.send("\u{1b}[A");

    muxlo.wait_for(":project notes");
}

#[test]
fn a_word_that_is_not_a_command_is_reported_and_nothing_happens() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send(CTRL_G);
    muxlo.send(":teleport\r");

    muxlo.wait_for("teleport is not a command");

    assert!(muxlo.screen().contains("> notes"));
}

#[test]
fn an_agent_that_reports_in_marks_its_tab() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send(&format!(
        "{} agent codex '{{\"type\":\"agent-turn-complete\"}}'\r",
        muxlo_binary().display()
    ));

    muxlo.wait_for_tab('+');
}

#[test]
fn scrolling_back_reaches_output_that_left_the_screen() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send("for i in $(seq 1 300); do echo LINE_$i; done\r");
    muxlo.wait_for("LINE_300");

    muxlo.send(CTRL_G);
    muxlo.send(CTRL_U);

    muxlo.wait_until(
        |line| line.contains("LINE_270"),
        "scrolling back never reached the earlier output",
    );

    assert!(!muxlo.screen().contains("LINE_300"));

    muxlo.send("gb");

    muxlo.wait_until(
        |line| line.contains("LINE_300"),
        "jumping to the bottom never came back",
    );
}

#[test]
fn the_wheel_scrolls_the_session_and_leaves_the_sidebar_alone() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send("for i in $(seq 1 300); do echo LINE_$i; done\r");
    muxlo.wait_for("LINE_300");

    muxlo.send(&WHEEL_UP_IN_SIDEBAR.repeat(10));
    muxlo.send(CTRL_G);
    muxlo.wait_for("NOR");

    let screen = muxlo.screen();

    assert!(
        screen.contains("LINE_300"),
        "the wheel over the sidebar moved the session\n{screen}"
    );

    muxlo.send(&WHEEL_UP_IN_SESSION.repeat(10));

    muxlo.wait_until(
        |line| line.contains("LINE_260"),
        "the wheel over the session never reached the earlier output",
    );

    assert!(!muxlo.screen().contains("LINE_300"));
}

#[test]
fn the_wheel_reaches_a_program_that_asked_for_the_mouse() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send("printf '\\033[?1000h\\033[?1006h'; echo RE''ADY; exec cat -v\r");
    muxlo.wait_for("READY");

    muxlo.send(WHEEL_UP_IN_SESSION);

    muxlo.wait_for("^[[<64;30;10M");
}

#[test]
fn hiding_the_sidebar_leaves_only_the_session() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("PROJECTS");

    muxlo.send(CTRL_G);
    muxlo.send(" z");

    muxlo.wait_for_screen(
        |screen| !screen.contains("PROJECTS") && !screen.contains("TABS"),
        "the sidebar never went away",
    );

    muxlo.send(" z");

    muxlo.wait_for("PROJECTS");
}

#[test]
fn a_session_outlives_the_interface_that_started_it() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");
    muxlo.send(CTRL_G);
    muxlo.send(":new sh\r");
    muxlo.wait_for("2 sh");
    drop(muxlo);

    let listed = yard.muxlo(&["session", "list"]);

    assert!(listed.contains("notes"), "{listed}");

    let mut again = yard.open(&notes);

    again.wait_for("2 sh");
}

#[test]
fn leaving_insert_mode_runs_the_hook_we_configured() {
    let yard = Yard::new();
    let notes = yard.directory("notes");
    let marker = yard.root.join("switched");
    yard.hook("normal", "touch", &marker.to_string_lossy());

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send(CTRL_G);
    muxlo.wait_for_screen(|screen| screen.contains("NOR"), "normal mode never arrived");

    assert!(marker.exists(), "the hook never ran");
}

#[test]
fn quitting_from_normal_mode_hands_the_keyboard_back() {
    let yard = Yard::new();
    let notes = yard.directory("notes");
    let marker = yard.root.join("handed-back");
    yard.hook("insert", "touch", &marker.to_string_lossy());

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send(CTRL_G);
    muxlo.send(":q\r");
    muxlo.wait_for_exit();

    assert!(marker.exists(), "the keyboard was never handed back");
}

#[test]
fn a_key_an_input_method_composed_says_so_until_the_next_key() {
    let yard = Yard::new();
    let notes = yard.directory("notes");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send(CTRL_G);
    muxlo.send("\u{3153}");
    muxlo.wait_for("input method");

    muxlo.send("i");
    muxlo.wait_for_screen(
        |screen| !screen.contains("input method"),
        "the complaint never went away",
    );
}

#[test]
fn a_hook_that_hangs_is_stopped_instead_of_taking_the_interface_with_it() {
    let yard = Yard::new();
    let notes = yard.directory("notes");
    yard.hook("normal", "sleep", "30");

    let mut muxlo = yard.open(&notes);
    muxlo.wait_for("> notes");

    muxlo.send(CTRL_G);
    muxlo.wait_for("took longer than a second");

    muxlo.send(CTRL_G);
    muxlo.wait_for_screen(
        |screen| screen.contains("INS"),
        "the interface never answered again",
    );
}

struct Yard {
    root: PathBuf,
}

struct Muxlo {
    keys: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    output: Receiver<Vec<u8>>,
    parser: Processor<StdSyncHandler>,
    term: Term<VoidListener>,
}

impl Yard {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);

        let root = std::env::temp_dir().join(format!(
            "muxlo-it-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));

        fs::create_dir_all(root.join("run")).expect("the yard should be ours to make");
        fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o700))
            .expect("the runtime directory should be ours alone");

        Self { root }
    }

    fn directory(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);

        fs::create_dir_all(&path).expect("the project directory should be ours to make");

        path
    }

    fn hook(&self, mode: &str, program: &str, argument: &str) {
        let directory = self.root.join("config/muxlo");

        fs::create_dir_all(&directory).expect("the config directory should be ours to make");
        fs::write(
            directory.join("hooks.toml"),
            format!("[{mode}]\nprogram = \"{program}\"\nargs = [\"{argument}\"]\n"),
        )
        .expect("the hooks should be ours to write");
    }

    fn register(&self, path: &Path) {
        self.muxlo(&["project", "add", &path.to_string_lossy()]);
    }

    fn projects(&self) -> String {
        fs::read_to_string(self.root.join("config/muxlo/projects.toml")).unwrap_or_default()
    }

    fn muxlo(&self, arguments: &[&str]) -> String {
        let output = Command::new(muxlo_binary())
            .args(arguments)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .output();

        match output {
            Ok(output) => String::from_utf8_lossy(&output.stdout).to_string(),
            Err(_) => String::new(),
        }
    }

    fn open(&self, project: &Path) -> Muxlo {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("a pty should open");

        let mut command = CommandBuilder::new(muxlo_binary());
        command.cwd(project);
        command.env("TERM", "xterm-256color");
        command.env("XDG_CONFIG_HOME", self.root.join("config"));
        command.env("XDG_RUNTIME_DIR", self.root.join("run"));

        let child = pair
            .slave
            .spawn_command(command)
            .expect("muxlo should start");
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().expect("the pty should read");
        let keys = pair.master.take_writer().expect("the pty should write");
        let (sender, output) = mpsc::channel();

        thread::spawn(move || {
            let mut buffer = [0u8; 8192];

            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 || sender.send(buffer[..read].to_vec()).is_err() {
                    break;
                }
            }
        });

        Muxlo {
            keys,
            child,
            output,
            parser: Processor::new(),
            term: Term::new(Config::default(), &Size, VoidListener),
        }
    }
}

impl Drop for Yard {
    fn drop(&mut self) {
        let _ = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_muxlo")))
            .args(["daemon", "stop"])
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            .output();

        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Muxlo {
    fn send(&mut self, keys: &str) {
        self.keys
            .write_all(keys.as_bytes())
            .expect("the keys should reach muxlo");
        self.keys.flush().expect("the keys should reach muxlo");
    }

    fn wait_for_exit(&mut self) {
        let deadline = Instant::now() + PATIENCE;

        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }

            thread::sleep(Duration::from_millis(20));
        }

        panic!("muxlo never quit");
    }

    fn sidebar(&self) -> String {
        self.screen()
            .lines()
            .map(|line| line.chars().take(SIDEBAR).collect::<String>())
            .map(|line| line.trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn wait_for(&mut self, needle: &str) {
        let owned = needle.to_string();

        self.wait_until(
            |line| line.contains(&owned),
            &format!("{needle:?} never showed up"),
        );
    }

    fn wait_for_screen(&mut self, matches: impl Fn(&str) -> bool, complaint: &str) {
        let deadline = Instant::now() + PATIENCE;

        loop {
            if matches(&self.screen()) {
                return;
            }

            self.pump(deadline, complaint);
        }
    }

    fn wait_for_tab(&mut self, mark: char) {
        let deadline = Instant::now() + PATIENCE;

        loop {
            let marked = self
                .sidebar()
                .lines()
                .any(|line| line.starts_with("> 1 ") && line.ends_with(mark));

            if marked {
                return;
            }

            self.pump(deadline, &format!("no tab was ever marked {mark:?}"));
        }
    }

    fn wait_until(&mut self, matches: impl Fn(&str) -> bool, complaint: &str) {
        let deadline = Instant::now() + PATIENCE;

        loop {
            if self.screen().lines().any(&matches) {
                return;
            }

            self.pump(deadline, complaint);
        }
    }

    fn pump(&mut self, deadline: Instant, complaint: &str) {
        let left = deadline.saturating_duration_since(Instant::now());

        if left.is_zero() {
            panic!("{complaint}\n---- screen ----\n{}", self.screen());
        }

        match self
            .output
            .recv_timeout(left.min(Duration::from_millis(250)))
        {
            Ok(bytes) => self.parser.advance(&mut self.term, &bytes),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!(
                    "{complaint}, and muxlo closed the terminal\n{}",
                    self.screen()
                )
            }
        }
    }

    fn screen(&self) -> String {
        let grid = self.term.grid();

        (0..grid.screen_lines())
            .map(|row| {
                let line: String = (0..grid.columns())
                    .map(|column| grid[Point::new(row.into(), column.into())].c)
                    .collect();

                line.trim_end().to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Drop for Muxlo {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Size;

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        ROWS as usize
    }

    fn screen_lines(&self) -> usize {
        ROWS as usize
    }

    fn columns(&self) -> usize {
        COLS as usize
    }
}

fn muxlo_binary() -> PathBuf {
    let muxlo = PathBuf::from(env!("CARGO_BIN_EXE_muxlo"));
    let daemon = muxlo.with_file_name("muxlod");

    assert!(
        daemon.is_file(),
        "{} is not built, so these tests have no daemon to drive; run cargo test --workspace",
        daemon.display()
    );

    muxlo
}
