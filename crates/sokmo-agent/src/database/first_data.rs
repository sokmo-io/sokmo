//! What a program and its package make in a new data folder. An installation that was cut off is begun again
//! only when nothing else is there: any other name is a person's.

pub struct FirstData {
    pub names: &'static [&'static str],
    /// Those of the names that are folders. They have only files.
    pub folders: &'static [&'static str],
    /// Whether the program makes this file in one of the folders.
    pub is_file: fn(folder: &str, name: &str) -> bool,
    /// Makes it all in an empty folder. Its argument is the version.
    pub script: &'static str,
}

pub const MYSQL: FirstData = FirstData {
    names: MYSQL_NAMES,
    folders: MYSQL_FOLDERS,
    is_file: is_of_mysql,
    script: include_str!("first-data.sh"),
};

pub const MARIADB: FirstData = FirstData {
    names: MARIADB_NAMES,
    folders: MARIADB_FOLDERS,
    is_file: is_of_mariadb,
    script: include_str!("first-data-mariadb.sh"),
};

/// Everything that MySQL 8.4 and 9.7 and their packages make in a new folder with Sokmo's settings, also
/// what is there only for a moment. Read from installations that were cut off, on Ubuntu 24.04 and 26.04.
const MYSQL_NAMES: &[&str] = &[
    "#ib_16384_0.dblwr",
    "#ib_16384_1.dblwr",
    "#innodb_redo",
    "#innodb_temp",
    "auto.cnf",
    "ca-key.pem",
    "ca.pem",
    "check_sector_size",
    "client-cert.pem",
    "client-key.pem",
    "ib_buffer_pool",
    "ib_buffer_pool.incomplete",
    "ibdata1",
    "ibtmp1",
    "is_writable",
    "mysql",
    "mysql.ibd",
    "mysql_upgrade_history",
    "mysqld_tmp_file_case_insensitive_test.lower-test",
    "o_direct_test",
    "performance_schema",
    "private_key.pem",
    "private_key.pem.temp",
    "public_key.pem",
    "public_key.pem.temp",
    "server-cert.pem",
    "server-key.pem",
    "sys",
    "undo_001",
    "undo_002",
    "undo_1_trunc.log",
    "undo_2_trunc.log",
];

/// The folders of [`MYSQL_NAMES`]. They have only files.
const MYSQL_FOLDERS: &[&str] = &["#innodb_redo", "#innodb_temp", "mysql", "performance_schema", "sys"];

/// The tables of `performance_schema` in MySQL 8.4 and 9.7, as MySQL names their files: after 16 characters
/// a name is cut.
const MEASURES: &str = "\
    accounts binary_log_trans cond_instances data_lock_waits data_locks error_log events_errors_su \
    events_stages_cu events_stages_hi events_stages_su events_statement events_transacti events_waits_cur \
    events_waits_his events_waits_sum file_instances file_summary_by_ global_status global_variable_ \
    global_variables host_cache hosts keyring_componen keyring_keys log_status memory_summary_b memory_summary_g \
    metadata_locks mutex_instances objects_summary_ performance_time persisted_variab prepared_stateme \
    processlist replication_appl replication_asyn replication_conn replication_grou rwlock_instances \
    session_account_ session_connect_ session_status session_variable setup_actors setup_consumers \
    setup_instrument setup_loggers setup_meters setup_metrics setup_objects setup_threads socket_instances \
    socket_summary_b status_by_accoun status_by_host status_by_thread status_by_user table_handles \
    table_io_waits_s table_lock_waits temporary_accoun threads tls_channel_stat user_defined_fun \
    user_variables_b users variables_by_thr variables_info variables_metada";

/// Whether MySQL makes this file in one of [`MYSQL_FOLDERS`]. Many of the names have a number. A name that is
/// only like one of them is a person's.
fn is_of_mysql(folder: &str, name: &str) -> bool {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    // `general_log_213.sdi` describes the table `general_log`.
    let described = name
        .strip_suffix(".sdi")
        .and_then(|name| name.rsplit_once('_'))
        .filter(|(_, id)| number(id))
        .map(|(table, _)| table);
    match folder {
        "#innodb_redo" => name
            .strip_prefix("#ib_redo")
            .is_some_and(|rest| number(rest.strip_suffix("_tmp").unwrap_or(rest))),
        "#innodb_temp" => name
            .strip_prefix("temp_")
            .and_then(|rest| rest.strip_suffix(".ibt"))
            .is_some_and(number),
        "mysql" => {
            ["general_log.CSM", "general_log.CSV", "slow_log.CSM", "slow_log.CSV"].contains(&name)
                || described.is_some_and(|table| ["general_log", "slow_log"].contains(&table))
        }
        "performance_schema" => described.is_some_and(|table| MEASURES.split(' ').any(|name| name == table)),
        "sys" => name == "sys_config.ibd",
        _ => false,
    }
}

/// The same for MariaDB 11.8 and 12.3. Read many times a second from new folders while they were made,
/// started, upgraded and stopped.
const MARIADB_NAMES: &[&str] = &[
    "aria_log.00000001",
    "aria_log_control",
    "ddl_recovery-backup.log",
    "ddl_recovery.log",
    "debian-11.8.flag",
    "debian-12.3.flag",
    "ib_buffer_pool",
    "ib_buffer_pool.incomplete",
    "ib_logfile0",
    "ib_logfile101",
    "ibdata1",
    "ibtmp1",
    "mariadb_upgrade_info",
    "multi-master.info",
    "mysql",
    "mysqld_tmp_file_case_insensitive_test.lower-test",
    "performance_schema",
    "sys",
    "tc.log",
    "undo001",
    "undo002",
    "undo003",
];

const MARIADB_FOLDERS: &[&str] = &["mysql", "performance_schema", "sys"];

/// The tables of `mysql` in MariaDB 11.8 and 12.3 that Aria has, then those of the other two engines. `user`
/// is a view there.
const ARIA_TABLES: &str = "\
    column_stats columns_priv db event func global_priv help_category help_keyword help_relation help_topic \
    index_stats plugin proc procs_priv proxies_priv roles_mapping servers table_stats tables_priv time_zone \
    time_zone_leap_second time_zone_name time_zone_transition time_zone_transition_type";
const CSV_TABLES: &str = "general_log slow_log";
const INNODB_TABLES: &str = "gtid_slave_pos innodb_index_stats innodb_table_stats transaction_registry";

/// The views of `sys` that are there twice, once with `x$` before the name.
const TWO_VIEWS: &str = "\
    host_summary host_summary_by_file_io host_summary_by_file_io_type host_summary_by_stages \
    host_summary_by_statement_latency host_summary_by_statement_type innodb_buffer_stats_by_schema \
    innodb_buffer_stats_by_table innodb_lock_waits io_by_thread_by_latency io_global_by_file_by_bytes \
    io_global_by_file_by_latency io_global_by_wait_by_bytes io_global_by_wait_by_latency latest_file_io \
    memory_by_host_by_current_bytes memory_by_thread_by_current_bytes memory_by_user_by_current_bytes \
    memory_global_by_current_bytes memory_global_total processlist schema_index_statistics \
    schema_table_lock_waits schema_table_statistics schema_table_statistics_with_buffer \
    schema_tables_with_full_table_scans session statement_analysis statements_with_errors_or_warnings \
    statements_with_full_table_scans statements_with_runtimes_in_95th_percentile statements_with_sorting \
    statements_with_temp_tables user_summary user_summary_by_file_io user_summary_by_file_io_type \
    user_summary_by_stages user_summary_by_statement_latency user_summary_by_statement_type \
    wait_classes_global_by_avg_latency wait_classes_global_by_latency waits_by_host_by_latency \
    waits_by_user_by_latency waits_global_by_latency";
/// Those without the second one, and those that have only the second one.
const PLAIN_VIEWS: &str = "\
    metrics privileges_by_table_by_level ps_check_lost_instrumentation schema_auto_increment_columns \
    schema_object_overview schema_redundant_indexes schema_unused_indexes session_ssl_status version";
const X_VIEWS: &str = "\
    ps_digest_95th_percentile_by_avg_us ps_digest_avg_latency_distribution ps_schema_table_statistics_io \
    schema_flattened_keys";

/// The ending has to fit the table: `user.CSV` in the folder of MariaDB is what a person saved there.
fn is_of_mariadb(folder: &str, name: &str) -> bool {
    let has = |names: &str, name: &str| names.split(' ').any(|known| known == name);
    let Some((table, ending)) = name.rsplit_once('.') else {
        return false;
    };
    if !MARIADB_FOLDERS.contains(&folder) {
        return false;
    }
    match (folder, ending) {
        (_, "opt") => table == "db",
        ("mysql", "frm") => {
            table == "user"
                || [ARIA_TABLES, CSV_TABLES, INNODB_TABLES]
                    .iter()
                    .any(|names| has(names, table))
        }
        // The description of a view while it is written.
        ("mysql", "frm~") => table == "user",
        ("mysql", "MAD" | "MAI") => has(ARIA_TABLES, table),
        ("mysql", "CSM" | "CSV") => has(CSV_TABLES, table),
        ("mysql", "ibd") => has(INNODB_TABLES, table),
        // The only table of `sys`.
        ("sys", "MAD" | "MAI") => table == "sys_config",
        ("sys", "frm" | "frm~") => match table.strip_prefix("x@0024") {
            Some(view) => has(TWO_VIEWS, view) || has(X_VIEWS, view),
            None => has(TWO_VIEWS, table) || has(PLAIN_VIEWS, table) || name == "sys_config.frm",
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_is_only_like_one_of_mariadb_is_a_persons() {
        for (folder, name) in [
            ("mysql", "db.opt"),
            ("mysql", "global_priv.MAD"),
            ("mysql", "gtid_slave_pos.ibd"),
            ("mysql", "general_log.CSV"),
            ("mysql", "user.frm~"),
            ("performance_schema", "db.opt"),
            ("sys", "x@0024statement_analysis.frm"),
            ("sys", "sys_config.MAI"),
        ] {
            assert!(is_of_mariadb(folder, name), "{folder}/{name}");
        }
        for (folder, name) in [
            ("mysql", "shop.ibd"),
            ("mysql", "global_priv.MAD.old"),
            ("mysql", "user"),
            // The name of a table, and the ending of another kind of table.
            ("mysql", "user.CSV"),
            ("mysql", "user.MAD"),
            ("mysql", "global_priv.CSV"),
            ("mysql", "global_priv.ibd"),
            ("mysql", "general_log.MAD"),
            ("mysql", "gtid_slave_pos.MAI"),
            ("mysql", "global_priv.frm~"),
            ("sys", "host_summary.ibd"),
            ("sys", "host_summary.CSV"),
            ("sys", "sys_config.ibd"),
            ("sys", "x@0024sys_config.frm"),
            ("sys", "x@0024version.frm"),
            ("sys", "schema_flattened_keys.frm"),
            ("shop", "db.opt"),
            ("mysql", "x@0024user.frm"),
            ("performance_schema", "accounts.frm"),
            ("sys", "orders.frm"),
        ] {
            assert!(!is_of_mariadb(folder, name), "{folder}/{name}");
        }
        assert!(MARIADB_FOLDERS.iter().all(|folder| MARIADB_NAMES.contains(folder)));
    }
}
