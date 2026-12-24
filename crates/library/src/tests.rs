use super::*;

fn fake(path: &str, hash: &str, info: PhotoInfo) -> Scanned {
    Scanned {
        path: path.into(),
        size: 10,
        hash: hash.into(),
        width: 4,
        height: 3,
        info,
        side: Default::default(),
    }
}
fn shot(taken: &str, camera: &str, iso: u32) -> PhotoInfo {
    PhotoInfo {
        taken: Some(taken.into()),
        model: Some(camera.into()),
        iso: Some(iso),
        ..Default::default()
    }
}

fn sample() -> (Library, Vec<i64>) {
    let l = Library::in_memory().unwrap();
    let b = l.new_import("test").unwrap();
    let root = if cfg!(windows) { "C:/p" } else { "/p" };
    let v = [
        fake(
            &format!("{root}/a/one.jpg"),
            "1",
            shot("2025:06:01 10:00:00", "Alpha", 100),
        ),
        fake(
            &format!("{root}/a/b/two.dng"),
            "2",
            shot("2025:07:01 10:00:00", "Beta", 800),
        ),
        fake(&format!("{root}/a_b/three_100%.png"), "1", PhotoInfo::default()),
    ];
    let ids = v.iter().map(|s| l.add(s, b).unwrap().unwrap()).collect();
    assert_eq!(l.add(&v[0], b).unwrap(), None, "the same path must not be added twice");
    (l, ids)
}

#[test]
fn filters_and_sorting() {
    let (mut l, ids) = sample();
    let q = |l: &Library, f: Filter| l.ids(&f).unwrap();
    assert_eq!(q(&l, Filter::default()), [ids[1], ids[0], ids[2]]);
    let root = if cfg!(windows) { "C:/p" } else { "/p" };
    // The underscore in "a_b" must not act as a wildcard, nor "a" match "a_b".
    assert_eq!(
        q(
            &l,
            Filter {
                folder: Some(format!("{root}/a")),
                sort: Sort::Name,
                ascending: true,
                ..Default::default()
            }
        ),
        [ids[0], ids[1]]
    );
    assert_eq!(
        q(
            &l,
            Filter {
                text: "100%".into(),
                ..Default::default()
            }
        ),
        [ids[2]]
    );
    assert_eq!(
        q(
            &l,
            Filter {
                camera: Some("Beta".into()),
                ..Default::default()
            }
        ),
        [ids[1]]
    );
    assert_eq!(
        q(
            &l,
            Filter {
                iso: Some((400, 1600)),
                ..Default::default()
            }
        ),
        [ids[1]]
    );
    assert_eq!(
        q(
            &l,
            Filter {
                from: Some("2025:06:01".into()),
                to: Some("2025:06:01".into()),
                ..Default::default()
            }
        ),
        [ids[0]]
    );
    assert_eq!(
        q(
            &l,
            Filter {
                duplicates: true,
                ..Default::default()
            }
        )
        .len(),
        2
    );
    l.set_rating(&ids[..2], 4).unwrap();
    l.set_flag(&ids[..1], -1).unwrap();
    assert_eq!(
        q(
            &l,
            Filter {
                min_rating: 3,
                flag: Some(0),
                ..Default::default()
            }
        ),
        [ids[1]]
    );
    l.add_keywords(&ids[2..], &["Sea".into(), " ".into(), "sea".into()])
        .unwrap();
    assert_eq!(l.keywords(ids[2]).unwrap(), ["Sea"]);
    assert_eq!(
        q(
            &l,
            Filter {
                text: "sea".into(),
                ..Default::default()
            }
        ),
        [ids[2]]
    );
}

#[test]
fn albums_copies_and_settings() {
    let (mut l, ids) = sample();
    let a = l.new_album("Best", None, None).unwrap();
    l.album_add(a, &ids).unwrap();
    l.album_add(a, &ids).unwrap();
    l.album_remove(a, &ids[..1]).unwrap();
    let smart = Filter {
        camera: Some("Alpha".into()),
        ..Default::default()
    };
    l.new_album("Alpha", Some(a), Some(&smart)).unwrap();
    let v = l.albums().unwrap();
    assert_eq!((v[0].count, v[1].count), (1, 2));
    assert_eq!(v[0].smart.as_ref(), Some(&smart));
    let c = l.virtual_copy(ids[0]).unwrap();
    l.set_settings(&[c], Some("{\"values\":{\"exposure\":1}}")).unwrap();
    assert!(l.get(ids[0]).unwrap().unwrap().settings.is_none());
    assert_eq!(l.get(c).unwrap().unwrap().copy_of, Some(ids[0]));
    assert_eq!(
        l.ids(&Filter {
            recent: true,
            ..Default::default()
        })
        .unwrap(),
        [c]
    );
    l.remove(&ids[..1]).unwrap();
    assert!(l.get(c).unwrap().is_none(), "copies go with their original");
}

#[test]
fn a_large_catalog_stays_quick() {
    let l = Library::in_memory().unwrap();
    l.db.execute_batch("BEGIN").unwrap();
    for i in 0..50_000 {
        let s = fake(
            &format!("/big/{}/{i}.jpg", i % 100),
            &i.to_string(),
            shot("2025:01:01 00:00:00", "Alpha", i % 6400),
        );
        l.add(&s, 1).unwrap();
    }
    l.db.execute_batch("COMMIT").unwrap();
    let t = std::time::Instant::now();
    let ids = l
        .ids(&Filter {
            min_rating: 0,
            iso: Some((100, 3200)),
            ..Default::default()
        })
        .unwrap();
    assert!(ids.len() > 20_000);
    for id in ids.iter().take(200) {
        l.get(*id).unwrap().unwrap();
    }
    assert!(t.elapsed().as_secs() < 3, "{:?}", t.elapsed());
}

#[test]
fn ingest_copies_verifies_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("card/IMG.jpg");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    std::fs::write(&src, b"picture").unwrap();
    std::fs::write(src.with_extension("xmp"), "x").unwrap();
    let mut s = scan(&src).unwrap();
    s.info = shot("2025:06:01 10:11:12", "A/B:C", 100);
    let o = ingest::Options {
        to: dir.path().join("out"),
        names: "{year}/{camera}/{name}_{counter:2}".into(),
        backup: Some(dir.path().join("backup")),
        remove_source: false,
    };
    let a = ingest::ingest(&s, &o, 7).unwrap();
    assert!(a.path.ends_with("2025/A-B-C/IMG_07.jpg"), "{:?}", a.path);
    assert!(a.path.with_extension("xmp").exists() && dir.path().join("backup/2025/A-B-C/IMG_07.jpg").exists());
    let b = ingest::ingest(
        &s,
        &ingest::Options {
            backup: None,
            remove_source: true,
            ..o.clone()
        },
        7,
    )
    .unwrap();
    assert!(b.path.ends_with("IMG_07-2.jpg"));
    assert!(!src.exists() && a.path.exists());
    // A source that changed after scanning is refused and kept.
    std::fs::write(&src, b"something else").unwrap();
    assert!(
        ingest::ingest(
            &s,
            &ingest::Options {
                remove_source: true,
                ..o
            },
            8
        )
        .is_err()
    );
    assert!(src.exists());
}

#[test]
fn templates_cannot_escape() {
    let i = PhotoInfo {
        model: Some("../../x".into()),
        ..Default::default()
    };
    let t = |s: &str| ingest::template(s, Path::new("a.jpg"), &i, 3, 1);
    assert_eq!(t("{camera}/{name}").unwrap(), "..-..-x/a");
    assert!(t("../{name}").is_err() && t("{what}").is_err() && t("{name").is_err() && t("").is_err());
    assert_eq!(t("{name}-{rating}-{counter}").unwrap(), "a-3-001");
}

#[test]
fn sidecars_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let photo = dir.path().join("a.jpg");
    let s = xmp::Sidecar {
        rating: 4,
        label: 3,
        title: "A <b> & \"c\"".into(),
        keywords: vec!["sea".into(), "tom & co".into()],
    };
    assert!(xmp::write(&photo, &s).unwrap());
    assert_eq!(xmp::read(&xmp::sidecar_path(&photo).unwrap()).unwrap(), s);
    assert!(
        !xmp::write(&photo, &Default::default()).unwrap(),
        "existing sidecars are kept"
    );
    let other = "<x xmlns:r='http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:m='http://ns.adobe.com/xap/1.0/'><m:Rating>2</m:Rating></x>";
    assert_eq!(xmp::parse(other).unwrap().rating, 2);
}

#[test]
fn moved_folders_are_found_again() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("old/sub"), dir.path().join("new"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("a.png"), b"x").unwrap();
    let l = Library::open(&dir.path().join("c.db")).unwrap();
    let id = l.add(&scan(&old.join("a.png")).unwrap(), 1).unwrap().unwrap();
    std::fs::rename(dir.path().join("old"), &new).unwrap();
    assert!(!l.get(id).unwrap().unwrap().path.exists());
    let folder = l.folders().unwrap()[0].0.trim_end_matches("/sub").to_string();
    assert_eq!(l.relink_folder(&folder, &new).unwrap(), 1);
    assert!(l.get(id).unwrap().unwrap().path.exists());
    l.backup(&dir.path().join("b.db")).unwrap();
    assert_eq!(
        Library::open(&dir.path().join("b.db"))
            .unwrap()
            .count(&Filter::default())
            .unwrap(),
        1
    );
}
