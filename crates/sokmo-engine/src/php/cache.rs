//! What PHP keeps in memory from one deploy to the next.

/// The first agent that gives a release to PHP before its visitors, and then reloads PHP only when it has to
/// (`unit <id> refresh web`). An older one reloads at each deploy.
pub const KEEPS_PHP_AGENT: (u64, u64, u64) = (0, 19, 0);
