use std::error::Error as _;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use legis::client::Client;
use legis::model::{Member, ordinal};
use legis::service::{Cached, Legis};
use legis_core::http::ApiKey;
use legis_core::ids::{BioguideId, Chamber, Congress};
use legis_core::state::HouseSeat;
use legis_report::member::MemberReport;
use serde::Serialize;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List current members of one chamber
    Members {
        chamber: ChamberArg,
        #[arg(long)]
        json: bool,
    },
    /// Show one member
    Member {
        id: BioguideId,
        #[arg(long)]
        json: bool,
    },
    /// Write a PDF report for one member
    Report {
        id: BioguideId,
        /// Output file [default: ./<ID>.pdf, or ./<ID>.json with --data-only]
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Write the report's JSON data instead of the PDF
        #[arg(long)]
        data_only: bool,
    },
}

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Legis(#[from] legis::error::Error),
    #[error(transparent)]
    Report(#[from] legis_report::Error),
    #[error("writing {}", path.display())]
    Write { path: PathBuf, source: io::Error },
}

#[derive(Clone, Copy, ValueEnum)]
enum ChamberArg {
    Senate,
    House,
}

impl From<ChamberArg> for Chamber {
    fn from(arg: ChamberArg) -> Self {
        match arg {
            ChamberArg::Senate => Chamber::Senate,
            ChamberArg::House => Chamber::House,
        }
    }
}

fn main() -> ExitCode {
    dotenvy::dotenv().ok();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let cli = Cli::parse();

    let Ok(api_key) = ApiKey::new(std::env::var("LEGIS_API_KEY").unwrap_or_default()) else {
        eprintln!("error: set LEGIS_API_KEY (get a key at https://api.congress.gov/sign-up/)");
        return ExitCode::FAILURE;
    };
    let mut legis = Legis::new(Client::default(), api_key);

    match run(&mut legis, cli.command) {
        Ok(lines) => write_stdout(&lines),
        Err(e) => {
            eprintln!("error: {e}");
            let mut source = e.source();
            while let Some(cause) = source {
                eprintln!("  caused by: {cause}");
                source = cause.source();
            }
            ExitCode::FAILURE
        }
    }
}

fn write_stdout(lines: &[String]) -> ExitCode {
    let mut stdout = io::stdout().lock();
    for line in lines {
        if let Err(e) = writeln!(stdout, "{line}") {
            if e.kind() == io::ErrorKind::BrokenPipe {
                return ExitCode::SUCCESS;
            }
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

#[derive(Serialize)]
struct MemberList {
    congress: Congress,
    session: u8,
    members: Vec<Member>,
}

fn run(legis: &mut Legis, command: Command) -> Result<Vec<String>, CliError> {
    let mut out = Vec::new();
    match command {
        Command::Members { chamber, json } => {
            let chamber = Chamber::from(chamber);
            let all = legis.current_members()?;
            let today = all.as_of.to_zoned(TimeZone::UTC).date();
            let congress = Congress::for_date(today);
            let session = Congress::session_for(today);
            let mut members: Vec<Member> = all
                .value
                .into_iter()
                .filter(|m| m.chamber == chamber)
                .collect();
            members.sort_by(|a, b| {
                (a.state.code(), a.district, &a.name_inverted).cmp(&(
                    b.state.code(),
                    b.district,
                    &b.name_inverted,
                ))
            });
            if json {
                render_json(
                    &mut out,
                    &Cached {
                        value: MemberList {
                            congress,
                            session,
                            members,
                        },
                        as_of: all.as_of,
                    },
                );
            } else {
                out.push(format!(
                    "{} Congress, {} session",
                    ordinal(congress.get()),
                    ordinal(session.into())
                ));
                out.push(String::new());
                render_members(&mut out, &members, chamber);
            }
        }
        Command::Member { id, json } => {
            let member = legis.member(&id)?;
            if json {
                render_json(&mut out, &member);
            } else {
                render_member(&mut out, &member.value);
            }
        }
        Command::Report {
            id,
            output,
            data_only,
        } => {
            let member = legis.member(&id)?;
            let bills = legis.recent_sponsored(&id)?;
            let report = MemberReport::new(&member, &bills, Timestamp::now());
            let (bytes, extension) = if data_only {
                (legis_report::data_json(&report)?, "json")
            } else {
                (legis_report::render(&report)?, "pdf")
            };
            let path = output.unwrap_or_else(|| PathBuf::from(format!("{id}.{extension}")));
            if let Err(source) = std::fs::write(&path, bytes) {
                return Err(CliError::Write { path, source });
            }
            out.push(format!("wrote {}", path.display()));
        }
    }
    Ok(out)
}

fn render_json<T: Serialize>(out: &mut Vec<String>, value: &T) {
    out.push(serde_json::to_string_pretty(value).expect("domain types serialize"));
}

fn render_members(out: &mut Vec<String>, members: &[Member], chamber: Chamber) {
    let (header, right, rows): (&[&str], &[usize], Vec<Vec<String>>) = match chamber {
        Chamber::Senate => (
            &["ID", "Name", "State", "Party"],
            &[],
            members
                .iter()
                .map(|m| {
                    vec![
                        m.id.to_string(),
                        m.name.clone(),
                        m.state.code().to_string(),
                        m.party.as_str().to_string(),
                    ]
                })
                .collect(),
        ),
        Chamber::House => (
            &["ID", "Name", "State", "Dist", "Party"],
            &[3],
            members
                .iter()
                .map(|m| {
                    vec![
                        m.id.to_string(),
                        m.name.clone(),
                        m.state.code().to_string(),
                        house_seat_label(m),
                        m.party.as_str().to_string(),
                    ]
                })
                .collect(),
        ),
    };
    render_table(out, header, right, &rows);
}

fn render_table(out: &mut Vec<String>, header: &[&str], right: &[usize], rows: &[Vec<String>]) {
    let mut widths: Vec<usize> = header.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let format_row = |cells: &mut dyn Iterator<Item = &str>| {
        let cells: Vec<&str> = cells.collect();
        let last = cells.len() - 1;
        cells
            .iter()
            .enumerate()
            .map(|(i, cell)| {
                if right.contains(&i) {
                    format!("{cell:>width$}", width = widths[i])
                } else if i == last {
                    cell.to_string()
                } else {
                    format!("{cell:<width$}", width = widths[i])
                }
            })
            .collect::<Vec<_>>()
            .join("  ")
    };
    out.push(format_row(&mut header.iter().copied()));
    for row in rows {
        out.push(format_row(&mut row.iter().map(String::as_str)));
    }
}

fn house_seat_label(m: &Member) -> String {
    match (m.district, m.state.house_seat()) {
        (Some(district), _) => district.to_string(),
        (None, HouseSeat::Voting) => "AL".to_string(),
        (None, HouseSeat::Delegate) => "DL".to_string(),
        (None, HouseSeat::ResidentCommissioner) => "RC".to_string(),
    }
}

fn render_member(out: &mut Vec<String>, m: &Member) {
    let mut line = |label: &str, value: &str| out.push(format!("{label:<12} {value}"));
    line("Name:", &m.name);
    line("ID:", m.id.as_ref());
    let party = match m.details.as_ref() {
        Some(d) => format!("{} ({})", m.party.as_str(), d.party_code),
        None => m.party.as_str().to_string(),
    };
    line("Party:", &party);
    line(
        "State:",
        &format!("{} ({})", m.state.name(), m.state.code()),
    );
    let chamber = match m.chamber {
        Chamber::House => "House",
        Chamber::Senate => "Senate",
    };
    line("Chamber:", chamber);
    if m.chamber == Chamber::House {
        match (m.district, m.state.house_seat()) {
            (Some(district), _) => line("District:", &district.to_string()),
            (None, HouseSeat::Voting) => line("District:", "At-large"),
            (None, HouseSeat::Delegate | HouseSeat::ResidentCommissioner) => {}
        }
    }
    line("Current:", if m.is_current { "yes" } else { "no" });
    if let Some(d) = &m.details {
        line("Role:", &d.member_type);
        if let Some(year) = d.birth_year {
            line("Born:", &year.to_string());
        }
        if let Some(url) = &d.official_url {
            line("Website:", url);
        }
        if let Some(office) = &d.office {
            line(
                "Office:",
                &office
                    .address
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            line("Phone:", &office.phone);
        }
        if let Some(count) = d.sponsored_count {
            line("Sponsored:", &count.to_string());
        }
        if let Some(count) = d.cosponsored_count {
            line("Cosponsored:", &count.to_string());
        }
    }
    out.push("Terms:".to_string());
    for t in &m.terms {
        let years = match t.end_year {
            Some(end) => format!("{}–{end}", t.start_year),
            None => format!("{}–", t.start_year),
        };
        let chamber = match t.chamber {
            Chamber::House => "House",
            Chamber::Senate => "Senate",
        };
        let congress = t
            .congress
            .map(|c| format!("  Congress {c}"))
            .unwrap_or_default();
        out.push(format!("  {years:<10} {chamber:<7}{congress}"));
    }
}
