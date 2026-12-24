mod protocol;
#[cfg(windows)]
mod windows;

use dzybills_storage::support::{MAX_FILE_BYTES, MAX_LIFETIME_SECONDS, RecoveryRequestFile};
use ed25519_dalek::SigningKey;
use protocol::{Audit, PublicKey};
use std::{
    env,
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const USAGE: &str = "Set DZYBILLS_SUPPORT_DIR to an existing private operator directory.\nCommands: keygen | show-public-key | inspect <request-file> | audit <log-file> | approve <request-file> --operator <id> --expires-in-hours <1..168> --out <approval-file>";

fn main() -> ExitCode {
    match run(&env::args_os().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn directory() -> Result<PathBuf> {
    let dir = PathBuf::from(env::var_os("DZYBILLS_SUPPORT_DIR").ok_or(USAGE)?);
    if !dir.is_absolute() || !dir.is_dir() {
        return Err("Expected an absolute operator directory".into());
    }
    Ok(dir)
}

#[cfg(not(windows))]
fn key(_: &Path, _: bool) -> Result<SigningKey> {
    Err("Secure key storage requires Windows DPAPI".into())
}

#[cfg(windows)]
fn key(dir: &Path, generate: bool) -> Result<SigningKey> {
    use dzybills_storage::recovery_crypto::{protect_secret, unprotect_secret};
    use rand::{RngCore, rngs::OsRng};
    use zeroize::Zeroizing;
    let mut file = windows::open(&dir.join("signing.dpapi"), generate)?;
    if generate {
        let mut seed = Zeroizing::new([0u8; 32]);
        OsRng.try_fill_bytes(&mut *seed)?;
        file.write_all(&protect_secret(&*seed)?)?;
        file.sync_all()?;
        Ok(SigningKey::from_bytes(&seed))
    } else {
        let seed = Zeroizing::new(unprotect_secret(&bounded(file)?)?);
        Ok(SigningKey::from_bytes(seed.as_slice().try_into()?))
    }
}

fn bounded(file: File) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err("File too large".into());
    }
    Ok(bytes)
}

fn request(path: &Path) -> Result<(RecoveryRequestFile, i64)> {
    let bytes = bounded(File::open(path)?)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?;
    Ok((RecoveryRequestFile::parse(&bytes, now)?, now))
}

fn run(args: &[OsString]) -> Result<()> {
    match args {
        [cmd] if cmd == "--help" => println!("{USAGE}"),
        [cmd] if cmd == "keygen" || cmd == "show-public-key" => {
            let signing = key(&directory()?, cmd == "keygen")?;
            println!("{}", serde_json::to_string(&PublicKey::new(&signing))?);
        }
        [cmd, path] if cmd == "inspect" => {
            let (r, _) = request(path.as_ref())?;
            let mut review = serde_json::to_value(r)?;
            review
                .as_object_mut()
                .ok_or("Invalid request")?
                .remove("challenge");
            println!("{review}");
        }
        [cmd, path] if cmd == "audit" => {
            let mut reader = BufReader::new(File::open(path)?);
            loop {
                let mut line = String::new();
                if reader
                    .by_ref()
                    .take(MAX_FILE_BYTES as u64)
                    .read_line(&mut line)?
                    == 0
                {
                    break;
                }
                if !line.ends_with('\n') {
                    return Err("Incomplete audit entry".into());
                }
                let entry: Audit = serde_json::from_str(&line)?;
                println!("{}", serde_json::to_string(&entry)?);
            }
        }
        [cmd, path, flags @ ..] if cmd == "approve" && flags.len() == 6 => {
            let (mut operator, mut hours, mut out) = (None, None, None);
            for pair in flags.chunks_exact(2) {
                let value = &pair[1];
                match pair[0].to_str() {
                    Some("--operator") => operator = value.to_str(),
                    Some("--expires-in-hours") => {
                        hours = value.to_str().and_then(|s| s.parse::<i64>().ok())
                    }
                    Some("--out") => out = Some(Path::new(value)),
                    _ => return Err(USAGE.into()),
                }
            }
            let operator = operator.ok_or(USAGE)?;
            let hours = hours
                .filter(|h| (1..=MAX_LIFETIME_SECONDS / 3600).contains(h))
                .ok_or(USAGE)?;
            let out = out.ok_or(USAGE)?;
            let dir = directory()?;
            let (r, now) = request(path.as_ref())?;
            let (bytes, entry) = protocol::sign(&key(&dir, false)?, r, operator, now, hours)?;
            let mut options = OpenOptions::new();
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(0);
            }
            let mut audit = options
                .create(true)
                .append(true)
                .open(dir.join("audit.jsonl"))?;
            let mut output = File::create_new(out)?;
            // Record signing before releasing any bytes, even if delivery later fails.
            audit.write_all(format!("{}\n", serde_json::to_string(&entry)?).as_bytes())?;
            audit.sync_all()?;
            output.write_all(&bytes)?;
            output.sync_all()?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
