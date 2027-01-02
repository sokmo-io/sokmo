use super::*;

const EVERYTHING: RedisPlaces = RedisPlaces {
    cache: true,
    queue: true,
    sessions: true,
};
const NOTHING: RedisPlaces = RedisPlaces {
    cache: false,
    queue: false,
    sessions: false,
};
/// The lines about Redis in the example file of every Laravel app.
const EXAMPLE: &str = "APP_NAME=Laravel\nSESSION_DRIVER=database\nQUEUE_CONNECTION=database\nCACHE_STORE=database\n\
                       REDIS_CLIENT=phpredis\nREDIS_HOST=127.0.0.1\nREDIS_PASSWORD=null\nREDIS_PORT=6379\n";
const CONNECTED: &str = "REDIS_HOST=/run/shop-redis/redis.sock\nREDIS_PORT=0\nREDIS_CLIENT=phpredis\n";

fn app(runtime: Runtime, environment: &str) -> App<'_> {
    App {
        runtime,
        site_id: 12,
        slug: "shop",
        environment,
        config: Box::leak(readable(environment).into_boxed_slice()),
        usual: vec![
            (CACHE, "database".to_owned()),
            (QUEUE, "database".to_owned()),
            (SESSIONS, "database".to_owned()),
        ],
        needs: AppNeeds::default(),
    }
}

/// Every key that is there can be read, apart from those that hold a password.
fn readable(environment: &str) -> Vec<String> {
    environment
        .lines()
        .filter_map(|line| Some(line.split_once('=')?.0.to_owned()))
        .collect()
}

fn php(environment: &str) -> App<'_> {
    app(Runtime::Php, environment)
}

/// The new value of a key, or `None` when it does not change.
fn new(settings: &[Setting], key: &str) -> Option<Option<String>> {
    settings
        .iter()
        .find(|setting| setting.key == key)
        .map(|setting| setting.new.clone())
}

fn why(settings: &[Setting], key: &str) -> Option<Why> {
    settings.iter().find(|setting| setting.key == key)?.why
}

fn line(value: &str) -> Option<Option<String>> {
    Some(Some(value.to_owned()))
}

#[test]
fn the_address_from_the_example_file_is_nobodys_choice() {
    for environment in [
        EXAMPLE,
        "",
        "REDIS_HOST=localhost\n",
        "REDIS_HOST=::1\nREDIS_PORT=6379\n",
        "REDIS_HOST=null\n",
        "REDIS_URL=redis://127.0.0.1:6379\n",
        "REDIS_URL=redis://:secret@localhost/3\n",
        // Only half of what Sokmo wrote is left.
        "REDIS_HOST=/run/shop-redis/redis.sock\nREDIS_PORT=6379\n",
    ] {
        let app = php(environment);
        assert_eq!(app.unfit(NOTHING), None, "{environment}");
        let set = app.connection();
        let after = |key: &str| new(&set, key).unwrap_or_else(|| app.value(key).map(Some).unwrap_or_default());
        assert_eq!(
            after(HOST).as_deref(),
            Some("/run/shop-redis/redis.sock"),
            "{environment}"
        );
        assert_eq!(after(PORT).as_deref(), Some("0"), "{environment}");
        assert!(
            set.iter().all(|setting| setting.why != Some(Why::YourValue)),
            "{environment}"
        );
    }
    let set = php(EXAMPLE).connection();
    assert_eq!(why(&set, HOST), Some(Why::ExampleAddress));
    assert_eq!(set[0].now.as_deref(), Some("127.0.0.1"));
}

#[test]
fn a_redis_elsewhere_stays() {
    for environment in [
        "REDIS_HOST=redis.example.com\n",
        "REDIS_HOST=127.0.0.1\nREDIS_PORT=6380\n",
        // Without a host, Laravel looks at this machine.
        "REDIS_PORT=6380\n",
        "REDIS_PORT=${CACHE_PORT}\n",
        "REDIS_HOST=/run/other/redis.sock\n",
        "REDIS_HOST=${CACHE_SERVER}\n",
        "REDIS_URL=rediss://redis.example.com:6379\n",
        "REDIS_URL=redis://127.0.0.1:6380\n",
        // The address wins, but who names a host elsewhere has a Redis there.
        "REDIS_URL=redis://127.0.0.1\nREDIS_HOST=redis.example.com\n",
    ] {
        assert_eq!(php(environment).unfit(NOTHING), Some(Unfit::OwnRedis), "{environment}");
    }
    let go = "REDIS_URL=redis://redis.example.com:6379\n";
    assert_eq!(app(Runtime::Go, go).unfit(NOTHING), Some(Unfit::OwnRedis));
}

#[test]
fn the_login_of_the_example_goes_out_with_its_address() {
    let set = php("REDIS_HOST=127.0.0.1\nREDIS_USERNAME=dev\nREDIS_PASSWORD=not-real\n").connection();
    assert_eq!(new(&set, PASSWORD), Some(None));
    assert_eq!(new(&set, USERNAME), Some(None));
    assert_eq!(why(&set, PASSWORD), Some(Why::ExampleLogin));
    // The page says that there was one, never which.
    let password = set.iter().find(|setting| setting.key == PASSWORD).unwrap();
    assert!(password.hidden && password.now.is_none());
    let address = php("REDIS_URL=redis://:not-real@127.0.0.1\n").connection();
    assert!(!format!("{address:?}").contains("not-real"));
}

#[test]
fn the_prefix_is_fixed_and_belongs_to_one_site() {
    let one = php("APP_NAME=Laravel\n");
    let mut two = php("APP_NAME=Laravel\n");
    two.site_id = 13;
    let mut three = php("APP_NAME=Laravel\n");
    three.slug = "blog";
    assert_eq!(new(&one.connection(), PREFIX), line("shop-12-"));
    // The same system name on another server.
    assert_eq!(new(&two.connection(), PREFIX), line("shop-13-"));
    assert_eq!(new(&three.connection(), PREFIX), line("blog-12-"));

    let mut horizon = php("APP_NAME=Laravel\n");
    assert_eq!(new(&horizon.connection(), HORIZON_PREFIX), None);
    horizon.needs.horizon = Some(true);
    assert_eq!(new(&horizon.connection(), HORIZON_PREFIX), line("shop-12-horizon:"));
}

#[test]
fn a_prefix_that_is_there_or_in_use_stays() {
    for environment in [
        "REDIS_PREFIX=mine_\nHORIZON_PREFIX=ours:\n",
        "REDIS_PREFIX=\nHORIZON_PREFIX=\n",
    ] {
        let mut app = php(environment);
        app.needs.horizon = Some(true);
        assert_eq!(new(&app.connection(), PREFIX), None);
        assert_eq!(new(&app.connection(), HORIZON_PREFIX), None);
    }
    // Somebody took the line out since. The app wrote with the prefix from its name, so nothing may be added.
    assert_eq!(new(&php(CONNECTED).with_redis(EVERYTHING), PREFIX), None);
    // Rust and Go have none for jobs.
    assert_eq!(new(&app(Runtime::Rust, "").connection(), PREFIX), None);
}

#[test]
fn the_time_for_long_jobs_goes_with_the_queue_and_back() {
    let table = [
        ("DB_QUEUE_RETRY_AFTER=600\n", true, RETRY_REDIS, line("600")),
        (
            "DB_QUEUE_RETRY_AFTER=600\nREDIS_QUEUE_RETRY_AFTER=30\n",
            true,
            RETRY_REDIS,
            None,
        ),
        ("", true, RETRY_REDIS, None),
        ("REDIS_QUEUE_RETRY_AFTER=900\n", false, RETRY_DATABASE, line("900")),
        (
            "REDIS_QUEUE_RETRY_AFTER=900\nDB_QUEUE_RETRY_AFTER=600\n",
            false,
            RETRY_DATABASE,
            None,
        ),
    ];
    for (environment, to_redis, key, wanted) in table {
        let set = php(environment).moved(QUEUE, to_redis);
        assert_eq!(new(&set, key), wanted, "{environment}");
    }
    let set = php("DB_QUEUE_RETRY_AFTER=600\n").moved(QUEUE, true);
    assert_eq!(why(&set, RETRY_REDIS), Some(Why::LongJobs));
    // Only the queue takes it along.
    assert_eq!(
        new(&php("DB_QUEUE_RETRY_AFTER=600\n").moved(CACHE, true), RETRY_REDIS),
        None
    );
}

#[test]
fn clearing_the_cache_may_delete_nothing_else() {
    let table = [
        ("", None),
        ("REDIS_DB=2\nREDIS_CACHE_DB=3\n", None),
        ("REDIS_DB=null\n", None),
        ("REDIS_DB=1\n", Some(Unfit::OneDatabase)),
        ("REDIS_CACHE_DB=0\n", Some(Unfit::OneDatabase)),
        ("REDIS_DB=2\nREDIS_CACHE_DB=2\n", Some(Unfit::OneDatabase)),
        ("REDIS_CACHE_DB=${NUMBER}\n", Some(Unfit::OneDatabase)),
        ("REDIS_CACHE_CONNECTION=default\n", Some(Unfit::OneConnection)),
        ("REDIS_QUEUE_CONNECTION=cache\n", Some(Unfit::OneConnection)),
        // The app has a connection of its own there, and only its config says which database that is.
        ("REDIS_QUEUE_CONNECTION=jobs\n", None),
        ("REDIS_CACHE_CONNECTION=shared\n", None),
        // Whichever one it is, both are in it.
        (
            "REDIS_CACHE_CONNECTION=shared\nREDIS_QUEUE_CONNECTION=shared\n",
            Some(Unfit::OneConnection),
        ),
    ];
    for runtime in [Runtime::Php, Runtime::Rust, Runtime::Go] {
        for (environment, wanted) in table {
            assert_eq!(
                app(runtime, environment).unfit(NOTHING),
                wanted,
                "{runtime:?} {environment}"
            );
        }
    }
    // Laravel for PHP makes nothing of these words, and nothing is database 0 and the connection "default". The other
    // two take their usual value.
    for nothing in ["", "null", "(NULL)", "empty", "EMPTY", "(empty)"] {
        for (key, for_php) in [
            ("REDIS_DB", None),
            ("REDIS_CACHE_DB", Some(Unfit::OneDatabase)),
            ("REDIS_CACHE_CONNECTION", Some(Unfit::OneConnection)),
            ("REDIS_QUEUE_CONNECTION", None),
        ] {
            let line = format!("{key}={nothing}\n");
            assert_eq!(php(&line).unfit(NOTHING), for_php, "{line}");
            for runtime in [Runtime::Rust, Runtime::Go] {
                assert_eq!(app(runtime, &line).unfit(NOTHING), None, "{runtime:?} {line}");
            }
        }
    }
    // Its manager takes "default" for every name that PHP reads as false. For the other two they are names.
    for no_name in ["false", "(FALSE)", "0"] {
        let line = format!("REDIS_CACHE_CONNECTION={no_name}\n");
        assert_eq!(php(&line).unfit(NOTHING), Some(Unfit::OneConnection), "{line}");
        assert_eq!(
            php(&format!("REDIS_QUEUE_CONNECTION={no_name}\n")).queue_elsewhere(),
            None
        );
        for runtime in [Runtime::Rust, Runtime::Go] {
            assert_eq!(app(runtime, &line).unfit(NOTHING), None, "{runtime:?} {line}");
        }
    }
    // This connection counts only while the sign-ins are in Redis.
    let sessions = |lines: &str, places| php(&format!("SESSION_CONNECTION={lines}\n")).unfit(places);
    assert_eq!(sessions("cache", EVERYTHING), Some(Unfit::OneConnection));
    assert_eq!(sessions("cache", NOTHING), None);
    assert_eq!(sessions("default", EVERYTHING), None);
    let shared = "shared\nREDIS_CACHE_CONNECTION=shared";
    assert_eq!(sessions(shared, EVERYTHING), Some(Unfit::OneConnection));
    assert_eq!(sessions(shared, NOTHING), None);
    // An address with a database in it puts everything into that one. The new address names none.
    for runtime in [Runtime::Rust, Runtime::Go] {
        let set = app(runtime, "REDIS_URL=redis://127.0.0.1:6379/2\n").connection();
        let address = new(&set, URL).flatten().unwrap();
        assert!(address.ends_with("unix:///run/shop-redis/redis.sock"), "{address}");
    }
}

#[test]
fn a_rust_app_has_to_be_built_with_redis() {
    let table = [
        (Runtime::Rust, Some(false), Some(Unfit::NotBuiltWithRedis)),
        (Runtime::Rust, Some(true), None),
        // Nobody read its code yet. The site is asked after the change, and gets its old settings back.
        (Runtime::Rust, None, None),
        (Runtime::Go, Some(false), None),
        (Runtime::Php, Some(false), None),
    ];
    for (runtime, built, wanted) in table {
        let mut app = app(runtime, "");
        app.needs.built_with_redis = built;
        assert_eq!(app.unfit(NOTHING), wanted, "{runtime:?} {built:?}");
    }
}

#[test]
fn a_place_that_a_person_chose_needs_a_yes() {
    let set = php("QUEUE_CONNECTION=sqs\nCACHE_STORE=file\nREDIS_CLIENT=predis\n").with_redis(EVERYTHING);
    assert_eq!(why(&set, QUEUE), Some(Why::YourValue));
    assert_eq!(why(&set, CLIENT), Some(Why::YourValue));
    assert_eq!(why(&set, CACHE), None);
    assert_eq!(new(&set, SESSIONS), line("redis"));
}

#[test]
fn a_redis_with_none_of_the_three_is_connected_all_the_same() {
    let app = php("CACHE_STORE=database\nQUEUE_CONNECTION=database\n");
    let set = app.with_redis(NOTHING);
    assert_eq!(new(&set, HOST), line("/run/shop-redis/redis.sock"));
    assert_eq!(new(&set, CACHE), None);
    assert!(php(CONNECTED).is_connected());
    assert_eq!(php(CONNECTED).with_redis(NOTHING), []);
}

#[test]
fn leaving_redis_touches_only_what_leads_to_it() {
    let environment = format!("{CONNECTED}CACHE_STORE=redis\nQUEUE_CONNECTION=redis\nSESSION_DRIVER=cookie\n");
    let set = php(&environment).without_redis();
    assert_eq!(new(&set, CACHE), line("database"));
    assert_eq!(new(&set, QUEUE), line("database"));
    assert_eq!(new(&set, SESSIONS), None);
    assert_eq!(new(&set, HOST), Some(None));
    // A person connected the site elsewhere since, and its cache is there.
    let elsewhere = php("REDIS_HOST=redis.example.com\nCACHE_STORE=redis\n").without_redis();
    assert_eq!(elsewhere, []);
}

#[test]
fn a_pasted_file_does_not_quietly_lead_the_app_away() {
    let environment = format!("{CONNECTED}CACHE_STORE=redis\nREDIS_PREFIX=shop-12-\n");
    let app = php(&environment);
    for key in [
        HOST,
        PORT,
        URL,
        CLIENT,
        USERNAME,
        PASSWORD,
        PREFIX,
        DATABASE,
        CACHE_DATABASE,
        CACHE,
    ] {
        assert!(app.holds(key).is_some(), "{key}");
    }
    // The queue is in the database, so a paste may say so.
    assert_eq!(app.holds(QUEUE), None);
    assert_eq!(app.holds("APP_NAME"), None);
    // Without a Redis from Sokmo, the lines of a person are theirs.
    assert_eq!(php(EXAMPLE).holds(HOST), None);
}

#[test]
fn only_a_known_public_database_queue_has_a_name_on_the_page() {
    for runtime in [Runtime::Php, Runtime::Rust, Runtime::Go] {
        let queue = |lines| app(runtime, lines).database_queue();
        assert_eq!(queue("").as_deref(), Some("default"));
        assert_eq!(queue("DB_QUEUE=emails").as_deref(), Some("emails"));
        assert_eq!(queue("DB_QUEUE=${NAME}"), None);
        assert_eq!(queue("DB_QUEUE=bad/name"), None);
        assert_eq!(queue("DB_QUEUE=").is_some(), runtime != Runtime::Php);
    }
    let hidden = App {
        config: &[],
        ..php("DB_QUEUE=hiddenname")
    };
    assert_eq!(hidden.database_queue(), None);
}

#[test]
fn the_name_of_the_queue_goes_with_it() {
    let there = |lines: &str| php(&format!("{CONNECTED}{lines}")).moved(QUEUE, true);
    let set = there("DB_QUEUE=emails\n");
    assert_eq!(new(&set, "REDIS_QUEUE"), line("emails"));
    assert_eq!(why(&set, "REDIS_QUEUE"), Some(Why::SameQueue));
    // The new place has a name already, or it is the usual one.
    assert_eq!(new(&there("DB_QUEUE=emails\nREDIS_QUEUE=mails\n"), "REDIS_QUEUE"), None);
    assert_eq!(new(&there("DB_QUEUE=default\n"), "REDIS_QUEUE"), None);
    let back = php(&format!("{CONNECTED}QUEUE_CONNECTION=redis\nREDIS_QUEUE=mails\n")).moved(QUEUE, false);
    assert_eq!(new(&back, "DB_QUEUE"), line("mails"));
    // All three frameworks read these two. Only the one for PHP reads a time for long jobs.
    for runtime in [Runtime::Rust, Runtime::Go] {
        let app = app(runtime, "DB_QUEUE=emails\nDB_QUEUE_RETRY_AFTER=1900\n");
        let set = app.moved(QUEUE, true);
        assert_eq!(new(&set, "REDIS_QUEUE"), line("emails"), "{runtime:?}");
        assert_eq!(new(&set, "REDIS_QUEUE_RETRY_AFTER"), None, "{runtime:?}");
        assert_eq!(app.unwatched(true, &["emails".into()]), None, "{runtime:?}");
        assert_eq!(
            app.unwatched(true, &["default".into()]).as_deref(),
            Some("emails"),
            "{runtime:?}"
        );
    }
}

/// Laravel reads several words as nothing.
#[test]
fn a_queue_without_a_name_gets_one() {
    for nothing in ["", "null", "(NULL)", "empty", "EMPTY", "(empty)"] {
        for runtime in [Runtime::Php, Runtime::Rust, Runtime::Go] {
            let lines = format!("DB_QUEUE=emails\nREDIS_QUEUE={nothing}\n");
            let app = app(runtime, &lines);
            let set = app.moved(QUEUE, true);
            assert_eq!(new(&set, "REDIS_QUEUE"), line("emails"), "{runtime:?} {nothing}");
            assert_eq!(app.unwatched(true, &["emails".into()]), None, "{runtime:?} {nothing}");
        }
    }
}

/// Laravel for PHP would put the jobs into a queue without a name, and a worker for "default" does not look there.
#[test]
fn php_gets_the_usual_name_where_the_new_place_has_an_empty_one() {
    for nothing in ["", "null", "empty"] {
        for (from, to, to_redis) in [("DB_QUEUE", "REDIS_QUEUE", true), ("REDIS_QUEUE", "DB_QUEUE", false)] {
            for named in ["", "default"] {
                let mut lines = format!("{to}={nothing}\n");
                if !named.is_empty() {
                    lines.push_str(&format!("{from}={named}\n"));
                }
                let app = php(&lines);
                assert_eq!(new(&app.moved(QUEUE, to_redis), to), line("default"), "{lines}");
                assert_eq!(app.unwatched(to_redis, &["default".into()]), None, "{lines}");
                for runtime in [Runtime::Rust, Runtime::Go] {
                    let app = super::App { runtime, ..php(&lines) };
                    assert_eq!(new(&app.moved(QUEUE, to_redis), to), None, "{runtime:?} {lines}");
                    assert_eq!(
                        app.unwatched(to_redis, &["default".into()]),
                        None,
                        "{runtime:?} {lines}"
                    );
                }
            }
        }
    }
    // Only the app can read the old name, so nobody knows where the jobs go.
    let app = php("DB_QUEUE=${NAME}\nREDIS_QUEUE=\n");
    assert_eq!(app.unwatched(true, &["default".into()]).as_deref(), Some("REDIS_QUEUE"));
}

#[test]
fn a_queue_name_with_a_dollar_stops_the_move() {
    for runtime in [Runtime::Rust, Runtime::Go, Runtime::Php] {
        for name in [
            "$NAME",
            "${NAME}",
            "\"team-$NAME\"",
            "$(NAME)",
            "team\\${NAME}",
            "\"a # $NAME\"",
            "emails # $OLD",
        ] {
            for (driver, from, to, places) in [
                ("database", NAME_DATABASE, NAME_REDIS, EVERYTHING),
                ("redis", NAME_REDIS, NAME_DATABASE, NOTHING),
            ] {
                let lines = format!("QUEUE_CONNECTION={driver}\nNAME=emails\n{from}={name}\n");
                let site = app(runtime, &lines);
                let why = site.cannot_have(places).unwrap_or_default();
                assert!(why.starts_with(from), "{runtime:?} {lines}");
                // The queue stays where it is, and the others may move.
                let cache = RedisPlaces {
                    cache: true,
                    ..site.places()
                };
                assert_eq!(site.cannot_have(cache), None);
                // With a name at the destination, nothing has to go along.
                let lines = format!("{lines}{to}=emails\n");
                let site = app(runtime, &lines);
                assert_eq!(site.cannot_have(places), None);
            }
        }
    }
}

#[test]
fn a_site_that_goes_back_to_no_queue_needs_no_name() {
    let mut app = app(Runtime::Php, "QUEUE_CONNECTION=redis\nREDIS_QUEUE=${NAME}\n");
    assert!(app.cannot_have(NOTHING).is_some());
    app.usual = vec![(QUEUE, "sync".to_owned())];
    assert_eq!(app.cannot_have(NOTHING), None);
}

#[test]
fn only_a_connected_redis_waits_for_an_indirect_driver() {
    for key in [CACHE, QUEUE, SESSIONS] {
        let file = format!("{CONNECTED}{key}=${{DRIVER}}\n");
        assert_eq!(php(&file).still_leads(), [key]);
    }
}

#[test]
fn a_retry_time_from_another_key_cannot_be_left_behind() {
    for (driver, from, to, places) in [
        ("database", RETRY_DATABASE, RETRY_REDIS, EVERYTHING),
        ("redis", RETRY_REDIS, RETRY_DATABASE, NOTHING),
    ] {
        let file = format!("QUEUE_CONNECTION={driver}\nTIME=600\n{from}=${{TIME}}\n");
        let plain = format!("QUEUE_CONNECTION={driver}\n{from}=600 # $TIME\n");
        let site = php(&plain);
        assert_eq!(site.cannot_have(places), None);
        assert_eq!(new(&site.moved(QUEUE, places.queue), to), line("600"));
        let site = php(&file);
        assert!(site.cannot_have(places).is_some_and(|why| why.starts_with(from)));
        assert_eq!(site.cannot_have(site.places()), None);
        assert_eq!(php(&format!("{file}{to}=300\n")).cannot_have(places), None);
        for runtime in [Runtime::Rust, Runtime::Go] {
            assert_eq!(app(runtime, &file).cannot_have(places), None);
        }
    }
}
