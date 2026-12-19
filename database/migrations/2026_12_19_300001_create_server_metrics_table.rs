use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("server_metrics", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.timestamp("captured_at");

            // disk.sh
            table.big_integer("root_total_bytes").nullable();
            table.big_integer("root_used_bytes").nullable();
            table.big_integer("root_free_bytes").nullable();
            table.small_integer("root_used_percent").nullable();
            table.small_integer("root_inodes_used_percent").nullable();
            table.big_integer("home_total_bytes").nullable();
            table.big_integer("home_used_bytes").nullable();
            table.big_integer("home_free_bytes").nullable();
            table.small_integer("home_used_percent").nullable();
            table.small_integer("home_inodes_used_percent").nullable();
            table.boolean("home_same_fs").nullable();

            // memory.sh
            table.big_integer("mem_total_bytes").nullable();
            table.big_integer("mem_used_bytes").nullable();
            table.big_integer("mem_available_bytes").nullable();
            table.small_integer("mem_used_percent").nullable();
            table.big_integer("swap_total_bytes").nullable();
            table.big_integer("swap_used_bytes").nullable();
            table.small_integer("swap_used_percent").nullable();
            table.double("load_1m").nullable();
            table.double("load_5m").nullable();
            table.double("load_15m").nullable();
            table.integer("cpus").nullable();

            // reboot-required.sh
            table.boolean("reboot_required").nullable();
            table.text("reboot_required_packages").nullable();
            table.string("kernel_running").length(100).nullable();
            table.integer("updates_pending").nullable();
            table.integer("security_updates_pending").nullable();
            table.integer("services_need_restart").nullable();
            table.big_integer("uptime_seconds").nullable();

            // Why a check gave nothing, one line per failed script.
            table.text("errors").nullable();

            table.index(["server_id", "captured_at"]);
            table.index("captured_at");
        })
        .await
}
