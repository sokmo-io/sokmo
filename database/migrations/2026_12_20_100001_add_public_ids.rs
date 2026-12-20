use laravel::db::Transaction;

/// The statements that give one table its `public_id`. The tables are those whose rows appear in
/// URLs: their `bigint` keys stay for joins and foreign keys, and the URLs use `public_id`, so they
/// do not reveal how many rows there are or let anyone walk them.
macro_rules! public_id {
    ($table:literal) => {
        [
            concat!("ALTER TABLE ", $table, " ADD COLUMN public_id uuid"),
            // Existing rows get IDs from when they were created, so they sort as new ones would.
            concat!(
                "UPDATE ",
                $table,
                " SET public_id = sokmo_uuidv7(coalesce(created_at, now())::timestamptz)"
            ),
            concat!(
                "ALTER TABLE ",
                $table,
                " ALTER COLUMN public_id SET DEFAULT sokmo_uuidv7(), ALTER COLUMN public_id SET NOT NULL"
            ),
            concat!(
                "ALTER TABLE ",
                $table,
                " ADD CONSTRAINT ",
                $table,
                "_public_id_unique UNIQUE (public_id)"
            ),
        ]
    };
}

const TABLES: [[&str; 4]; 5] = [
    public_id!("teams"),
    public_id!("servers"),
    public_id!("sites"),
    public_id!("deployments"),
    public_id!("access_tokens"),
];

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // A version 7 UUID: the time in milliseconds, then random bits, so new IDs land at the end of
    // the index. PostgreSQL 18 has `uuidv7()`, but servers run 17, so Sokmo brings its own. It sets
    // the version bits of `gen_random_uuid()` (version 4) to 7 and writes the time over its first
    // 48 bits.
    tx.query(
        "CREATE OR REPLACE FUNCTION sokmo_uuidv7(at timestamptz DEFAULT clock_timestamp()) RETURNS uuid \
         LANGUAGE sql VOLATILE AS $$ \
           SELECT encode(set_bit(set_bit(overlay(uuid_send(gen_random_uuid()) \
             placing substring(int8send(floor(extract(epoch FROM at) * 1000)::bigint) FROM 3) FROM 1 FOR 6), \
             52, 1), 53, 1), 'hex')::uuid \
         $$",
    )
    .statement()
    .await?;

    for statements in TABLES {
        for statement in statements {
            tx.query(statement).statement().await?;
        }
    }

    Ok(())
}
