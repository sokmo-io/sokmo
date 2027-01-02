//! The destination: a file that another server, or somebody in its place, made with care.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::*;

fn entry(path: impl AsRef<Path>, kind: Kind) -> Entry {
    Entry {
        path: path.as_ref().into(),
        mode: Entry::mode(&kind, 0o644),
        changed: 1_800_000_000,
        kind,
    }
}

fn folder(path: &str) -> Entry {
    entry(path, Kind::Folder)
}

fn file(path: &str) -> Entry {
    entry(path, Kind::File(3))
}

fn link(path: &str, to: &str) -> Entry {
    entry(path, Kind::Link(to.into()))
}

/// The entries as they are, each file with three bytes, and the end.
fn tar(entries: &[Entry]) -> Vec<u8> {
    let mut all = Vec::new();
    for entry in entries {
        all.extend(entry.header());
        if let Kind::File(size) = entry.kind {
            all.extend([b'x'; 3]);
            all.resize(all.len() + entry::padding(size), 0);
        }
    }
    all.extend(entry::END);
    all
}

fn about(entries: &[Entry]) -> Packed {
    let files = entries.iter().filter(|entry| matches!(entry.kind, Kind::File(_)));
    Packed {
        files: entries.len() as u32,
        unpacked: 3 * files.count() as u64,
    }
}

fn checked(entries: &[Entry]) -> Result<(), JobProblem> {
    check_it(&gzip(&tar(entries)), about(entries))
}

const UNSAFE: Result<(), JobProblem> = Err(JobProblem::ReleaseUnsafe);
const DAMAGED: Result<(), JobProblem> = Err(JobProblem::BackupDamaged);

#[test]
fn no_path_leads_out_and_nothing_is_written_through_a_link() {
    assert_eq!(
        checked(&[folder("a"), file("a/b"), link("a/c", "../d"), file("d")]),
        Ok(())
    );
    let cases: [&[Entry]; 20] = [
        &[file("/etc/cron.d/x")],
        &[file("../x")],
        &[folder("a"), file("a/../../x")],
        &[folder("a"), file("a/..")],
        &[file("./x")],
        &[folder("a"), file("a//x")],
        &[folder("a/")],
        &[file("")],
        &[folder(".")],
        // Through a link, also one that stays inside, and one under the name of a folder that was there.
        &[link("a", "b"), file("a/x")],
        &[folder("a"), link("a", "b"), file("a/x")],
        &[file("a"), file("a/x")],
        &[file("a/x")],
        // Twice, and out of order.
        &[file("a"), file("a")],
        &[file("b"), file("a")],
        &[link("a", "/etc")],
        &[link("a", "../x")],
        &[folder("a"), link("a/b", "c/../../../x")],
        &[link("a", "")],
        &[folder("a"), file("a/x"), file("b"), file("a/y")],
    ];
    for (number, case) in cases.into_iter().enumerate() {
        assert_eq!(checked(case), UNSAFE, "{number}");
    }
}

#[test]
fn what_a_deploy_makes_itself_cannot_come_along() {
    for name in [".env", "storage", ".sokmo-release", ".sokmo-not-live"] {
        assert_eq!(checked(&[file(name)]), UNSAFE, "{name}");
    }
    let cached = [
        folder("bootstrap"),
        folder("bootstrap/cache"),
        file("bootstrap/cache/config.php"),
    ];
    assert_eq!((checked(&cached[..2]), checked(&cached)), (Ok(()), UNSAFE));
    assert_eq!(checked(&[folder("public"), link("public/storage", "x")]), UNSAFE);
    let shipped = [folder("public"), folder("public/storage"), file("public/storage/a.pdf")];
    assert_eq!(checked(&shipped), Ok(()));
}

/// Changes a field of the first header, and makes its sum right again.
fn with(at: usize, bytes: &[u8]) -> Result<(), JobProblem> {
    let entries = [file("a")];
    let mut all = tar(&entries);
    all[at..at + bytes.len()].copy_from_slice(bytes);
    all[148..156].fill(b' ');
    let sum: u32 = all[..512].iter().map(|byte| u32::from(*byte)).sum();
    all[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    check_it(&gzip(&all), about(&entries))
}

#[test]
fn only_one_form_of_an_entry_is_taken() {
    assert_eq!(with(0, b"b"), Ok(()));
    // Old file, hard link, devices, a pipe, settings of pax, a sparse file, a list of a folder.
    for sign in b"\x0013467xgSDVMN" {
        assert_eq!(with(156, &[*sign]), UNSAFE, "{}", *sign as char);
    }
    for mode in [
        &b"0004755"[..],
        b"0002755",
        b"0001644",
        b"0000664",
        b"0000646",
        b"0000044",
        b"   0644",
    ] {
        assert_eq!(with(100, mode), UNSAFE, "{mode:?}");
    }
    // The number of an owner, and the name.
    assert_eq!((with(108, b"0001750"), with(265, b"root")), (UNSAFE, UNSAFE));
    // A size that programs read in different ways, and a name that goes on behind its end.
    assert_eq!(with(124, b"\x80\0\0\0\0\0\0\0\0\0\0\x03"), UNSAFE);
    assert_eq!((with(2, b"b"), with(345, b"../..")), (UNSAFE, UNSAFE));
    // The newer form of the same.
    assert_eq!(with(257, b"ustar\x0000"), UNSAFE);
}

#[test]
fn each_changed_byte_outside_the_content_is_found() {
    let entries = [folder("a"), file(&format!("a/{}", "n".repeat(120))), link("b", "a")];
    let whole = tar(&entries);
    assert_eq!(check_it(&gzip(&whole), about(&entries)), Ok(()));
    let content: Vec<_> = (0..whole.len()).filter(|at| whole[*at] == b'x').collect();
    assert_eq!(content.len(), 3);
    // What of a long name does not fit into the header stands only in one place: another name is another file.
    let long = 2 * 512 + 100..2 * 512 + 122;
    for at in (0..whole.len()).filter(|at| !content.contains(at) && !long.contains(at)) {
        let mut changed = whole.clone();
        changed[at] ^= 1;
        assert!(check_it(&gzip(&changed), about(&entries)).is_err(), "{at}");
    }
    for length in 0..whole.len() {
        assert!(check_it(&gzip(&whole[..length]), about(&entries)).is_err(), "{length}");
    }
}

#[test]
fn names_can_be_any_bytes_and_the_longest_ones() {
    let odd = OsStr::from_bytes(b"\xff\xfe-\x01");
    let long = "l".repeat(200);
    let entries = [
        entry(format!("{long}/").trim_end_matches('/'), Kind::Folder),
        entry(Path::new(&long).join(odd), Kind::Link(format!("../{long}").into())),
        entry(odd, Kind::File(3)),
    ];
    assert_eq!(checked(&entries), Ok(()));
    let mut bytes = &tar(&entries)[..];
    assert_eq!(Entry::read(&mut bytes).unwrap().as_ref(), Some(&entries[0]));
    assert_eq!(Entry::read(&mut bytes).unwrap().as_ref(), Some(&entries[1]));
    assert_eq!(checked(&[file(&"n".repeat(5000))]), UNSAFE);
}

#[test]
fn the_file_ends_where_it_says_and_holds_what_was_announced() {
    let entries = [file("a"), file("b")];
    let (whole, right) = (tar(&entries), about(&entries));
    let more = |extra: &[u8]| check_it(&gzip(&[&whole[..], extra].concat()), right);
    assert_eq!(more(b""), Ok(()));
    // `tar` and `gzip` have different ideas of what comes after the end.
    assert_eq!(more(&tar(&[file("c")])), UNSAFE);
    assert_eq!(more(&[0; 512]), UNSAFE);
    let twice = [gzip(&whole), gzip(&whole)].concat();
    assert_eq!(check_it(&twice, right), UNSAFE);
    assert_eq!(check_it(&[&gzip(&whole)[..], b"x"].concat(), right), UNSAFE);

    let packed = gzip(&whole);
    for cut in [1, 8, packed.len() / 2, packed.len() - 1] {
        assert_eq!(check_it(&packed[..packed.len() - cut], right), DAMAGED, "{cut}");
    }
    let mut flipped = packed.clone();
    *flipped.iter_mut().rev().nth(5).unwrap() ^= 1;
    assert_eq!(check_it(&flipped, right), DAMAGED);

    for (files, unpacked) in [(1, 6), (3, 6), (2, 5), (2, 7)] {
        assert_eq!(
            check_it(&packed, Packed { files, unpacked }),
            DAMAGED,
            "{files} {unpacked}"
        );
    }
}

#[test]
fn a_small_file_that_unpacks_without_an_end_is_not_read_to_it() {
    let refused_early = |plain: &[u8], packed: Packed| {
        let whole = gzip(plain);
        let mut left = &whole[..];
        assert_eq!(check::check(&mut left, &copy(packed)), DAMAGED);
        assert!(left.len() > whole.len() / 2, "{} of {}", left.len(), whole.len());
    };
    // One file that is larger than announced.
    let size = 1 << 20;
    let header = entry("a", Kind::File(size)).header();
    let large = [&header[..], noise(size as usize).as_bytes(), &entry::END].concat();
    refused_early(&large, Packed { files: 1, unpacked: 9 });
    // More files than announced.
    let many: Vec<_> = (1000..9999).map(|name| file(&name.to_string())).collect();
    refused_early(
        &tar(&many),
        Packed {
            files: 5,
            ..about(&many)
        },
    );
}

#[test]
fn an_entry_has_one_longer_name_and_no_row_of_them() {
    let long = file(&"n".repeat(200)).header();
    let (note, header) = long.split_at(long.len() - 512);
    let linked = link("b", &"t".repeat(200)).header();
    let (link_note, _) = linked.split_at(linked.len() - 512);
    let read = |bytes: &[u8]| Entry::read(&mut &*bytes).map(|entry| entry.is_some());
    assert_eq!(read(&[note, header].concat()), Ok(true));
    // Refused at the second one: to read on would fill the memory.
    for row in [[note, note], [link_note, link_note], [note, link_note]] {
        assert_eq!(read(&row.concat()), Err(JobProblem::ReleaseUnsafe));
    }
}
