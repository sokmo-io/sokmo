use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // No rows for the servers of today: they keep what their web server does until somebody changes it.
    tx.schema()
        .create("visitor_answers", |table| {
            table.id();
            table.foreign_id("server_id").constrained().cascade_on_delete();
            table.string("question").length(16);
            table.string("answer").length(16);
            // A site that goes leaves the short page behind.
            table.foreign_id("site_id").nullable().constrained().null_on_delete();
            table.string("address").length(500).nullable();
            // Without a title it is the standard page.
            table.string("title").length(80).nullable();
            table.string("text").length(400).nullable();
            table.binary("logo").nullable();
            table.string("logo_version").length(16).nullable();
            // Missing while the server does not have it yet.
            table.timestamp("applied_at").nullable();
            table.timestamps();

            table.unique(["server_id", "question"]);
            table.index("site_id");
        })
        .await?;
    tx.query(
        "ALTER TABLE visitor_answers
            ADD CONSTRAINT visitor_answers_question_known CHECK (question IN ('address', 'domain')),
            ADD CONSTRAINT visitor_answers_answer_known CHECK (answer IN ('page', 'site', 'send', 'nothing')),
            ADD CONSTRAINT visitor_answers_address_given CHECK (answer <> 'send' OR address IS NOT NULL)",
    )
    .statement()
    .await
    .map(|_| ())
}
