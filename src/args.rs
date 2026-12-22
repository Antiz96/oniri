//! Arguments definition and shell completion & man page generation

use anyhow::Context;
use clap::{Command, CommandFactory, Parser, Subcommand};
use clap_complete::{Generator, Shell, generate};
use clap_mangen::Man;
use clap_mangen::roff::{Roff, bold, roman};
use std::io;

// Arguments and help message
#[derive(Parser)]
#[command(
    author,
    version,
    about = "A tool that automatically maximizes the only window of a niri workspace.",
    long_about = "A tool that automatically maximizes the only window of a niri workspace (with optional tiling layout mode).

Start oniri from your niri config: `spawn-at-startup \"oniri\"` or `spawn-sh-at-startup \"oniri <options>\"`.",
    after_help = "For more information, see the oniri(1) man page.",
    help_template = "{about}

{usage-heading} {usage}

{all-args} {after-help}"
)]
pub struct Args {
    #[arg(
        short = 'F',
        long,
        help = "Only maximize the first opened window, do not act on the last remaining one"
    )]
    pub first_only: bool,

    #[arg(
        short = 'T',
        long,
        help = "Unmaximize the first window when opening a second one, like in a tiling compositor"
    )]
    pub tiling_layout: bool,

    #[arg(short = 'E', long, help = "Maximize windows to edges")]
    pub edges_maximizing: bool,

    #[arg(
        short = 'R',
        long,
        help = "Reclaim empty screen space left by closed or moved windows"
    )]
    pub reclaim_space: bool,

    #[arg(
        short = 'H',
        long,
        help = "Set the height size tolerance (in pixels) when comparing the window size to the output size\nto determine if the window is maximized or not",
        value_name = "NUMBER",
        default_value_t = 150
    )]
    pub height_tolerance: i32,

    #[arg(
        short = 'W',
        long,
        help = "Set the width size tolerance (in pixels) when comparing the window size to the output size\nto determine if the window is maximized or not",
        value_name = "NUMBER",
        default_value_t = 150
    )]
    pub width_tolerance: i32,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

// Subcommands
#[derive(Subcommand)]
pub enum Commands {
    #[command(about = "Generate shell completion for the specified shell")]
    Completion {
        #[arg(value_enum)]
        shell: Shell,
    },

    #[command(about = "Generate the man page")]
    Manual,
}

// Print shell completions
pub fn print_completions<G: Generator>(generator: G, cmd: &mut Command) {
    generate(
        generator,
        cmd,
        cmd.get_name().to_string(),
        &mut io::stdout(),
    );
}

// Print man page with customized sections ordering and content
pub fn print_manual() -> anyhow::Result<()> {
    let man = Man::new(Args::command())
        .title("oniri")
        .section("1")
        .date(r"\&") // Empty place holder for the date, it doesn't bring much value and may be a source of non-determinism
        .manual("Oniri Manual");
    let mut roff = Roff::default();
    let mut stdout = io::stdout();

    // Title section
    man.render_title(&mut stdout)
        .context("Failed to render man page title")?;

    // Name section
    man.render_name_section(&mut stdout)
        .context("Failed to render man page name section")?;

    // Description section
    // By default (and according to the man page convention), this section is after the synopsis section
    //
    // But I personally think it makes more sense to have the synopsis section right before the
    // options section (as the synopsis section refers to the existing options)
    man.render_description_section(&mut stdout)
        .context("Failed to render man page description section")?;

    // Synopsis section
    man.render_synopsis_section(&mut stdout)
        .context("Failed to render man page synopsis section")?;

    // Options section
    man.render_options_section(&mut stdout)
        .context("Failed to render man page options section")?;

    // Subcommands section
    // Manually re-written because the default renderer references subcommands as separate man pages
    // (e.g. "cmd-subcommand(1)"), while those man pages do not exist for this project
    //
    // Iterate through each subcommand and reformat its name as "cmd subcommand" instead
    roff.control("SH", ["SUBCOMMANDS"]);
    for sub in Args::command()
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set())
    {
        roff.control("TP", []);
        roff.text([bold(format!("oniri {}", sub.get_name()))]);

        if let Some(about) = sub.get_about().or_else(|| sub.get_long_about()) {
            roff.text([roman(about.to_string())]);
        }
    }
    roff.control("TP", []); // The built-in help subcommand is hidden by default, so we manually write it
    roff.text([bold("oniri help")]);
    roff.text([roman(
        "Print the general help message or the help of the given subcommand(s)",
    )]);
    roff.to_writer(&mut stdout)
        .context("Failed to render man page subcommands section")?;
    roff = Roff::default();

    // Exit status section
    // Manually written because it does not exist in the `clap_mangen` "Man" impl
    roff.control("SH", ["EXIT STATUS"]);
    for (code, description) in [
        ("0", "OK"),
        ("3", "Failed to create or acquire the lockfile"),
        ("4", "Failed to initialize niri IPC socket connections"),
        ("5", "Failed to initialize the window(s) / workspace(s) map"),
        ("6", "Failed to read events from the niri IPC"),
        ("7", "Failed to initialize the output(s) map"),
        ("99", "Failed to generate the man page"),
    ] {
        roff.control("TP", []);
        roff.text([bold(code)]);
        roff.text([roman(description)]);
    }
    roff.to_writer(&mut stdout)
        .context("Failed to render man page exit status section")?;
    roff = Roff::default();

    // See Also section
    // Manually written because it does not exist in the `clap_mangen` "Man" impl
    roff.control("SH", ["SEE ALSO"]);
    roff.text([roman("https://niri-wm.github.io/niri")]);
    roff.control("br", []);
    roff.text([roman("https://crates.io/crates/niri-ipc")]);
    roff.to_writer(&mut stdout)
        .context("Failed to render man page see also section")?;
    roff = Roff::default();

    // Bugs section
    // Manually written because it does not exist in the `clap_mangen` "Man" impl
    roff.control("SH", ["BUGS"]);
    roff.text([roman(
        "Please report bugs at <https://github.com/Antiz96/oniri/issues>",
    )]);
    roff.to_writer(&mut stdout)
        .context("Failed to render man page bugs section")?;

    // Authors section
    man.render_authors_section(&mut stdout)
        .context("Failed to render man page authors section")?;

    Ok(())
}
