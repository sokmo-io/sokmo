use laravel::model::model;
use laravel::time::Timestamp;

/// Which file is the file of a backup. Every file has a key of its own, and this is a hash of it, so a file that
/// somebody put in its place has another one. See [`crate::actions::backup_seals`].
#[model]
pub struct BackupSeal {
    pub id: u64,
    pub team_id: u64,
    /// Also of a backup that is deleted.
    pub backup_id: u64,
    pub seal: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
