//! `bushidoblade2_convert DISC [OUTDIR] [--jobs N]`: the whole conversion, with its offline gallery.

use anyhow::{Result, bail};
use ok_converter_common::{
    disc::Disc,
    io::{Ctx, StdFs, jobs_from, print_line},
};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(args) {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run(mut args: Vec<String>) -> Result<()> {
    let jobs = jobs_from(&args);
    if let Some(i) = args.iter().position(|a| a == "--jobs") {
        args.drain(i..(i + 2).min(args.len()));
    }
    let (disc, out) = match &args[..] {
        [disc] if !disc.starts_with('-') => (disc, "out"),
        [disc, out] if !disc.starts_with('-') => (disc, out.as_str()),
        _ => bail!("usage: bushidoblade2_convert DISC [OUTDIR] [--jobs N]"),
    };
    let disc = Disc::open_path(Path::new(disc))?;
    print_line(&disc.summary());
    ok_bushido_blade2_converter::convert(&Ctx { out: &StdFs(out.into()), log: &print_line, jobs }, disc.data()?)?;
    print_line(&format!("Open {}", Path::new(out).join("index.html").display()));
    Ok(())
}
