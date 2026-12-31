/** An earlier setup of Sokmo is still on the server, and nobody agreed yet to connect it here. */
export interface SokmoBefore {
    /** The fingerprint of the old key, which the answer names. */
    key: string;
    /** Sites that are still registered there; null when the server did not say. */
    sites: number | null;
    /** This team removed it. Without that, another Sokmo can still manage it. */
    removed: { name: string; at: string } | null;
    /** Why it cannot be connected. */
    refusal: string | null;
}
