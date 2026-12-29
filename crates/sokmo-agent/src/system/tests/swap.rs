use super::*;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

const UNFINISHED: &str = "swapfile.sokmo.tmp";
const OLD: &str = "swapfile.sokmo.aB12cD34";

struct Disk {
    root: tempfile::TempDir,
    active: Cell<Option<&'static str>>,
}

impl Disk {
    fn new(active: Option<&'static str>) -> Result<Self> {
        Ok(Self {
            root: tempfile::tempdir()?,
            active: Cell::new(active),
        })
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name.trim_start_matches('/'))
    }

    fn shell(&self, args: &[&str]) -> Result<String> {
        // Keep the real shell, file tests and removals. Stand in for root and the Linux swap utilities.
        let setup = r#"
stat() {
    [ "$1 $2" = "-c %u:%h" ] || exit 1
    case "$3" in
        *OtherUid) echo 501:1 ;;
        *) ls -nd "$3" | awk '{print "0:" $2}' ;;
    esac
}
rm() {
    [ ! -e refuse ] || return 1
    case "$*" in
        *NoRemove) return 1 ;;
        *) command rm "$@" ;;
    esac
}
fallocate() { :; }
dd() { exit 1; }
mkswap() { echo "$1" >> made; }
mv() { command mv -n "$2" "$3"; }
"#;
        let mut local = args
            .iter()
            .map(|arg| arg.replace("/swapfile", "./swapfile"))
            .collect::<Vec<_>>();
        local[1].insert_str(0, setup);
        let output = Command::new("/bin/dash")
            .current_dir(self.root.path())
            .args(local)
            .output()?;
        // Like the real host: what a program writes to stderr is not part of the error.
        ensure!(output.status.success(), "/usr/bin/dash failed ({})", output.status);
        Ok(String::from_utf8(output.stdout)?)
    }
}

impl Host for Disk {
    fn exists(&self, path: &str) -> Result<bool> {
        match self.path(path).symlink_metadata() {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        assert_eq!(path, "/etc/fstab");
        Ok(Some("/swapfile none swap sw 0 0\n".into()))
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        match (program, args[0]) {
            ("/usr/sbin/swapon", "--show=NAME") => Ok(self.active.get().context("cannot read swap")?.into()),
            ("/usr/sbin/swapon", "/swapfile") => {
                ensure!(self.path("swapfile").is_file(), "missing swap file");
                self.active.set(Some("/swapfile"));
                Ok(String::new())
            }
            ("/usr/bin/df", _) => {
                for name in [OLD, UNFINISHED] {
                    ensure!(!self.exists(name)?, "{name} still takes up space at df");
                }
                Ok("Avail\n5000M".into())
            }
            ("/usr/bin/dash", _) => self.shell(args),
            _ => bail!("unexpected {program} {args:?}"),
        }
    }
}

#[test]
fn unfinished_swap_is_removed_before_free_space_is_measured() -> Result<()> {
    let disk = Disk::new(Some(""))?;
    for name in [UNFINISHED, OLD] {
        fs::write(disk.path(name), "unfinished")?;
    }
    let tuning = Tuning::new(1024, 0);
    tuning.swap(&disk)?;
    tuning.swap(&disk)?;
    assert_eq!(fs::read_to_string(disk.path("made"))?, format!("./{UNFINISHED}\n"));
    assert_eq!(disk.path("swapfile").metadata()?.mode() & 0o777, 0o600);
    assert!(!disk.exists(UNFINISHED)?);
    Ok(())
}

#[test]
fn active_swap_protects_only_its_own_file() -> Result<()> {
    let disk = Disk::new(Some("/dev/sda2\n  /swapfile.sokmo.1234ABcd\n"))?;
    let keep = [
        "swapfile",
        "swapfile.sokmo.1234ABcd",
        "swapfile.sokmo.OtherUid",
        "swapfile.sokmo.1234567",
        "swapfile.sokmo.123456789",
        "swapfile.sokmo.1234-678",
        "swapfile.sokmo.1234.678",
        "swapfile.sokmo.1234567_",
        "swapfile.sokmo.tmp.bak",
        "nested/swapfile.sokmo.12345678",
    ];
    fs::create_dir(disk.path("nested"))?;
    for name in keep.into_iter().chain([UNFINISHED, OLD]) {
        fs::write(disk.path(name), "keep")?;
    }
    symlink("swapfile", disk.path("swapfile.sokmo.Link1234"))?;
    fs::hard_link(disk.path("swapfile"), disk.path("swapfile.sokmo.Hard1234"))?;
    fs::create_dir(disk.path("swapfile.sokmo.Dir12345"))?;
    Tuning::new(1024, 0).swap(&disk)?;
    for name in keep {
        assert_eq!(fs::read_to_string(disk.path(name))?, "keep", "{name}");
    }
    assert!(disk.path("swapfile.sokmo.Link1234").is_symlink());
    assert!(disk.exists("swapfile.sokmo.Hard1234")?);
    assert!(disk.path("swapfile.sokmo.Dir12345").is_dir());
    assert!(!disk.exists(UNFINISHED)?);
    assert!(!disk.exists(OLD)?);
    Ok(())
}

#[test]
fn an_occupied_swap_path_is_never_reused_for_creation() -> Result<()> {
    let disk = Disk::new(Some(""))?;
    fs::write(disk.path("refuse"), "")?;
    fs::write(disk.path(UNFINISHED), "keep")?;
    let error = Tuning::new(1024, 0).swap(&disk).unwrap_err().to_string();
    assert!(error.contains("is in the way"), "{error}");
    assert!(error.contains("Could not remove an unfinished swap file"), "{error}");
    assert_eq!(fs::read_to_string(disk.path(UNFINISHED))?, "keep");
    assert!(!disk.exists("made")?);

    let disk = Disk::new(Some(""))?;
    symlink("missing", disk.path(UNFINISHED))?;
    assert!(Tuning::new(1024, 0).swap(&disk).is_err());
    assert!(disk.path(UNFINISHED).is_symlink());
    assert!(!disk.exists("missing")?);
    assert!(!disk.exists("made")?);
    Ok(())
}

#[test]
fn the_unfinished_name_can_itself_be_in_use_as_swap() -> Result<()> {
    let disk = Disk::new(Some("/swapfile.sokmo.tmp\n"))?;
    fs::write(disk.path(UNFINISHED), "keep")?;
    fs::write(disk.path(OLD), "")?;
    Tuning::new(1024, 0).swap(&disk)?;
    assert_eq!(fs::read_to_string(disk.path(UNFINISHED))?, "keep");
    assert!(!disk.exists(OLD)?);
    Ok(())
}

#[test]
fn a_failed_removal_is_reported_and_the_others_still_go() -> Result<()> {
    let disk = Disk::new(Some("/swapfile"))?;
    for name in ["swapfile", "swapfile.sokmo.NoRemove", OLD] {
        fs::write(disk.path(name), "")?;
    }
    let error = Tuning::new(1024, 0).swap(&disk).unwrap_err().to_string();
    assert_eq!(
        error,
        "Could not remove an unfinished swap file: ./swapfile.sokmo.NoRemove. Remove it by hand"
    );
    assert!(disk.exists("swapfile.sokmo.NoRemove")?);
    assert!(disk.exists("swapfile")?);
    assert!(!disk.exists(OLD)?);
    Ok(())
}

#[test]
fn an_unreadable_swap_list_leaves_every_file_alone() -> Result<()> {
    let disk = Disk::new(None)?;
    for name in [UNFINISHED, OLD] {
        fs::write(disk.path(name), "keep")?;
    }
    assert!(Tuning::new(1024, 0).swap(&disk).is_err());
    for name in [UNFINISHED, OLD] {
        assert_eq!(fs::read_to_string(disk.path(name))?, "keep");
    }
    Ok(())
}
