//! `kepler history`: what the agents of this machine, and of the ones beside it, did and wrote to each other.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use kepler_agent_history::{report::History, scan, store::Store, Order};

pub const USAGE: &str = "\
Usage of the history:
\tkepler history collect <folder>             read what is new on every machine and keep it there
\tkepler history show <folder> [--sample <n>] what is kept, with some messages to check by hand
\tkepler history scan                         read this machine: an order on the input, the events on the output";

pub fn run(args: &[String]) -> Result<()> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["scan"] => {
            let order: Order = serde_json::from_reader(std::io::stdin().lock())?;
            println!("{}", serde_json::to_string(&scan(&home()?, order))?);
        }
        ["collect", folder] => {
            let store = Store::open(Path::new(folder))?;
            let history = store.collect(&home()?)?;
            print(&history);
            for (name, read) in store.state()?.machines {
                for problem in read.problems {
                    println!("not measured on {name}: {problem}");
                }
            }
        }
        ["show", folder] => print(&Store::open(Path::new(folder))?.history()?),
        ["show", folder, "--sample", many] => {
            let history = Store::open(Path::new(folder))?.history()?;
            print(&history);
            let many: usize = many.parse().context("how many messages?")?;
            // The ids are digests: their order has nothing to do with time or people.
            let mut some: Vec<_> = history.messages.iter().collect();
            some.sort_by(|a, b| a.id.cmp(&b.id));
            for message in some.into_iter().take(many) {
                println!("{}", serde_json::to_string(message)?);
            }
        }
        _ => bail!("{USAGE}"),
    }
    Ok(())
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")
}

fn print(history: &History) {
    let messages = &history.messages;
    let count = |test: fn(&&kepler_agent_history::report::Message) -> bool| {
        messages.iter().filter(test).count()
    };
    println!("messages: {}", messages.len());
    println!("  seen where they arrived: {}", count(|m| m.arrived));
    println!(
        "  from or to unknown: {}",
        count(|m| m.from.is_none() || m.to.is_none())
    );
    println!("  answered: {}", count(|m| m.answered_by.is_some()));
    println!("  numbers alone: {}", count(|m| m.text.is_none()));
    println!("pairs: {}", history.pairs().len());
    let mut authors = std::collections::BTreeMap::new();
    for (author, _) in &history.prompts {
        *authors.entry(author).or_insert(0) += 1;
    }
    for (author, many) in authors {
        println!("words by {author:?}: {many}");
    }
    for (what, many) in &history.counts {
        println!("{what}: {many}");
    }
}
