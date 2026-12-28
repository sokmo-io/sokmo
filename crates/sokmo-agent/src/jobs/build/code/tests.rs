//! Small harmless archives, made here byte by byte, because no tar writes most of them.

use flate2::{Compression, write::GzEncoder};

use super::*;

const TOP: &str = "acme-shop-4f2a9c1";

#[derive(Default)]
struct Pack(Vec<u8>);

impl Pack {
    fn entry(mut self, kind: u8, path: &str, link: &str, mode: &str, data: &[u8]) -> Self {
        let mut header = [0; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        header[100..107].copy_from_slice(mode.as_bytes());
        header[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        header[156] = kind;
        header[157..157 + link.len()].copy_from_slice(link.as_bytes());
        header[257..263].copy_from_slice(b"ustar\0");
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        self.0.extend(header);
        self.0.extend(data);
        self.0.resize(self.0.len().next_multiple_of(512), 0);
        self
    }

    fn file(self, path: &str, data: &str) -> Self {
        self.entry(b'0', &format!("{TOP}/{path}"), "", "0000664", data.as_bytes())
    }

    fn link(self, path: &str, to: &str) -> Self {
        self.entry(b'2', &format!("{TOP}/{path}"), to, "0000777", b"")
    }

    fn note(self, name: &str, value: &str) -> Self {
        let rest = format!(" {name}={value}\n");
        let mut length = rest.len() + 1;
        while length != rest.len() + length.to_string().len() {
            length += 1;
        }
        self.entry(b'x', "note", "", "0000664", format!("{length}{rest}").as_bytes())
    }

    fn laravel(self) -> Self {
        self.file("artisan", "#!/usr/bin/env php")
            .file("composer.json", "{}")
            .file("public/index.php", "<?php")
    }

    fn packed(mut self) -> Vec<u8> {
        self.0.extend([0; 1024]);
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&self.0).unwrap();
        gz.finish().unwrap()
    }

    fn unpacked(self) -> (Result<Unpacked, JobProblem>, tempfile::TempDir) {
        self.within(LIMITS)
    }

    fn within(self, limits: Limits) -> (Result<Unpacked, JobProblem>, tempfile::TempDir) {
        let around = tempfile::tempdir().unwrap();
        let folder = around.path().join("app");
        fs::create_dir(&folder).unwrap();
        let result = unpack(GzDecoder::new(self.packed().as_slice()), &folder, limits);
        // Whatever an archive tries, nothing appears beside the folder.
        assert_eq!(fs::read_dir(around.path()).unwrap().count(), 1);
        (result, around)
    }
}

#[test]
fn the_code_comes_without_its_first_folder_and_with_long_names_links_and_modes() {
    use std::os::unix::fs::PermissionsExt;
    let long = format!("{}/{}.php", "a-long-folder".repeat(8), "ä file".repeat(20));
    let (result, around) = Pack::default()
        .entry(
            b'g',
            "pax_global_header",
            "",
            "0000666",
            b"52 comment=4f2a9c1e4f2a9c1e4f2a9c1e4f2a9c1e4f2a9c1e\n",
        )
        .entry(b'5', &format!("{TOP}/"), "", "0000775", b"")
        .entry(b'5', &format!("{TOP}/public/"), "", "0000775", b"")
        .laravel()
        .entry(b'0', &format!("{TOP}/bin/run"), "", "0000775", b"#!/bin/sh")
        .note("path", &format!("{TOP}/{long}"))
        .file("short", "long name")
        .link("docs/readme", "../composer.json")
        .link("public/storage", "/home/ada/shop/storage/app/public")
        .unpacked();
    assert_eq!(result.unwrap().files, 9);
    let app = around.path().join("app");
    assert_eq!(fs::read_to_string(app.join(&long)).unwrap(), "long name");
    assert_eq!(fs::read_to_string(app.join("docs/readme")).unwrap(), "{}");
    assert!(fs::symlink_metadata(app.join("public/storage")).is_err());
    let mode = |path: &str| fs::metadata(app.join(path)).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode("bin/run"), mode("artisan")), (0o755, 0o644));
    assert_eq!(look(&app, false), Ok(()));
}

#[test]
fn no_path_and_no_link_leads_out_of_the_code() {
    let entry = |path: &str| {
        Pack::default()
            .entry(b'0', path, "", "0000664", b"planted")
            .unpacked()
            .0
    };
    for path in [
        "../planted",
        "/planted",
        "acme/../../planted",
        "acme/a/../../../planted",
        "acme/./../../planted",
    ] {
        assert_eq!(entry(path), Err(JobProblem::CodeUnsafe), "{path}");
    }
    let link = |path: &str, to: &str| Pack::default().laravel().link(path, to).unpacked().0;
    for (path, to) in [
        ("planted", "/etc"),
        ("planted", ".."),
        ("a/planted", "../../planted"),
        ("a/planted", "b/../../../planted"),
        ("a/planted", "b/.."),
        ("planted", "./../planted"),
        ("planted", ""),
    ] {
        assert_eq!(link(path, to), Err(JobProblem::CodeUnsafe), "{path} -> {to}");
    }
    assert!(link("a/b/fine", "../../artisan").is_ok() && link("fine", "./artisan").is_ok());
    // The long name of a link counts too.
    let long = Pack::default().note("linkpath", "../../planted").link("a", "artisan");
    assert_eq!(long.unpacked().0, Err(JobProblem::CodeUnsafe));
}

#[test]
fn nothing_is_written_through_a_link_and_nothing_strange_is_made() {
    // Two links that are fine alone, and a file behind one of them.
    let (result, _around) = Pack::default()
        .laravel()
        .link("a", "public")
        .file("a/planted", "x")
        .unpacked();
    assert_eq!(result, Err(JobProblem::CodeUnsafe));
    for kind in *b"1346LS" {
        let pack = Pack::default().entry(kind, &format!("{TOP}/a"), "artisan", "0000664", b"");
        assert_eq!(pack.unpacked().0, Err(JobProblem::CodeUnsafe), "{}", char::from(kind));
    }
}

#[test]
fn too_much_code_ends_before_it_fills_the_disk() {
    let small = Limits {
        bytes: 4000,
        files: 3,
        repository: true,
    };
    assert!(Pack::default().laravel().within(small).0.is_ok());
    let one_more = Pack::default().laravel().file("README.md", "");
    assert_eq!(one_more.within(small).0, Err(JobProblem::CodeTooLarge));
    let large = Pack::default().file("large", &"0".repeat(4001));
    assert_eq!(large.within(small).0, Err(JobProblem::CodeTooLarge));
    // A header can say more than comes.
    let mut lies = Pack::default().file("a", &"0".repeat(5000));
    lies.0.truncate(600);
    assert_eq!(lies.unpacked().0, Err(JobProblem::CodeFailed));
}

#[test]
fn code_that_breaks_off_or_is_damaged_is_not_used() {
    let whole = Pack::default().laravel().packed();
    let unpack = |data: &[u8]| {
        let folder = tempfile::tempdir().unwrap();
        super::unpack(GzDecoder::new(data), folder.path(), LIMITS)
    };
    assert!(unpack(&whole).is_ok());
    for end in [0, 1, whole.len() / 2, whole.len() - 4] {
        assert_eq!(unpack(&whole[..end]), Err(JobProblem::CodeFailed), "{end}");
    }
    assert_eq!(unpack(b"<html>Not Found</html>"), Err(JobProblem::CodeFailed));
    let mut damaged = whole.clone();
    let last = damaged.len() - 6;
    damaged[last] ^= 0xff;
    assert_eq!(unpack(&damaged), Err(JobProblem::CodeFailed));
}

#[test]
fn what_github_leaves_out_or_a_server_cannot_do_is_said_before_the_build() {
    let pointer = "version https://git-lfs.github.com/spec/v1\noid sha256:planted\nsize 12345\n";
    let lfs = Pack::default().laravel().file("public/photo.jpg", pointer);
    assert_eq!(lfs.unpacked().0, Err(JobProblem::CodeUsesLfs));
    // GitHub can put the real files into its copy, and then nothing is missing.
    let real = Pack::default().laravel().file(".gitattributes", "*.jpg filter=lfs\n");
    assert!(real.unpacked().0.is_ok());

    let looked = |pack: Pack| {
        let (result, around) = pack.unpacked();
        result.unwrap();
        look(&around.path().join("app"), false)
    };
    let package = |text: &str| looked(Pack::default().laravel().file("package.json", text));
    assert_eq!(
        package(r#"{"scripts":{"build":"vite build"}}"#),
        Err(JobProblem::NeedsNode)
    );
    for none in [
        "{}",
        "",
        r#"{"scripts":{"build":" "}}"#,
        r#"{"scripts":{"dev":"vite"}}"#,
    ] {
        assert_eq!(package(none), Ok(()), "{none}");
    }
    // A later step builds it. What GitHub leaves out is still missing then.
    let with_frontend = |pack: Pack| {
        let (result, around) = pack.unpacked();
        result.unwrap();
        look(&around.path().join("app"), true)
    };
    let app = || {
        Pack::default()
            .laravel()
            .file("package.json", r#"{"scripts":{"build":"vite build"}}"#)
    };
    assert_eq!(with_frontend(app()), Ok(()));
    let theme = app().file(".gitmodules", "[submodule \"theme\"]\n");
    assert_eq!(with_frontend(theme), Err(JobProblem::CodeUsesSubmodules));
    assert_eq!(
        with_frontend(Pack::default().file("package.json", "{}")),
        Err(JobProblem::NotLaravel)
    );
    // As Git reads the names of sections.
    let modules = |text: &str| looked(Pack::default().laravel().file(".gitmodules", text));
    for some in [
        "[submodule \"theme\"]\n\tpath = theme\n",
        "[Submodule \"theme\"]\n\tpath = theme\n",
        "# The theme\n\t [SUBMODULE\t \"theme\"] path = theme\n",
        "\u{feff}[submodule.theme]\n\tpath = theme\n",
    ] {
        assert_eq!(modules(some), Err(JobProblem::CodeUsesSubmodules), "{some}");
    }
    for none in [
        "",
        "# [submodule \"theme\"]\n",
        "\t; [submodule \"theme\"]\n",
        "[submodules \"theme\"]\n",
        "[core]\n\tname = [submodule \"theme\"]\n",
    ] {
        assert_eq!(modules(none), Ok(()), "{none}");
    }
    assert_eq!(
        looked(Pack::default().file("api/artisan", "").file("README.md", "")),
        Err(JobProblem::NotLaravel)
    );
}

#[test]
fn every_reason_has_a_code_of_its_own_and_none_that_a_program_uses() {
    for (code, reason) in CODES {
        assert_eq!(problem(Some(code)), reason);
        assert_eq!(CODES.iter().filter(|(_, other)| *other == reason).count(), 1);
    }
    for other in [None, Some(1), Some(255)] {
        assert_eq!(problem(other), JobProblem::CodeFailed);
    }
}

/// What git itself writes, when it is here.
#[test]
fn curl_gets_one_address_and_no_other_setting() {
    let good = "https://codeload.example.com/acme/shop?token=planted";
    assert_eq!(settings(good), format!("url = \"{good}\"\n"));
    assert!(only_an_address(&settings(good)));
    for bad in [
        "",
        "http://codeload.example.com/a",
        "file:///etc/hostname",
        "https://codeload.example.com/a\"\noutput = \"x",
        "https://codeload.example.com/a\\",
        " https://codeload.example.com/a",
    ] {
        assert!(!only_an_address(&settings(bad)), "{bad:?}");
    }
    for bad in ["", good, "output = \"x\"\n"] {
        assert!(!only_an_address(bad), "{bad:?}");
        assert!(!only_an_address(&(settings(good) + bad + "\n")), "{bad:?}");
    }
}

#[test]
fn an_archive_of_git_is_read_whole() {
    let folder = tempfile::tempdir().unwrap();
    let repository = folder.path().join("shop");
    fs::create_dir_all(repository.join("public")).unwrap();
    let long = format!("{}/{}.blade.php", "resources-of-the-shop".repeat(6), "page".repeat(30));
    fs::create_dir_all(repository.join(&long).parent().unwrap()).unwrap();
    for (file, text) in [
        ("artisan", "a"),
        ("composer.json", "{}"),
        ("public/index.php", ""),
        (&long, "long"),
    ] {
        fs::write(repository.join(file), text).unwrap();
    }
    std::os::unix::fs::symlink("artisan", repository.join("link")).unwrap();
    let git = |args: &[&str]| {
        Command::new("git")
            .current_dir(&repository)
            .args([
                "-c",
                "user.name=Ada",
                "-c",
                "user.email=ada@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
    };
    if git(&["init", "--quiet"]).is_err() {
        return;
    }
    git(&["add", "--all"]).unwrap();
    git(&["commit", "--quiet", "--message", "Shop"]).unwrap();
    let archive = git(&["archive", "--format=tar.gz", "--prefix=acme-shop-1/", "HEAD"]).unwrap();
    let app = folder.path().join("app");
    fs::create_dir(&app).unwrap();
    unpack(GzDecoder::new(archive.stdout.as_slice()), &app, LIMITS).unwrap();
    assert_eq!(fs::read_to_string(app.join(&long)).unwrap(), "long");
    assert_eq!(fs::read_link(app.join("link")).unwrap(), Path::new("artisan"));
    assert_eq!(look(&app, false), Ok(()));
}
