import type { PublicId, ServerRole, Timestamp } from './models';

/** The five parts of a server that the checks are about. */
export type SecurityGroup = 'sign_in' | 'network' | 'updates' | 'sites' | 'data';

export type SecurityStanding = 'fine' | 'look' | 'accepted' | 'not_read' | 'does_not_apply';

export interface SecuritySource {
    name: string;
    url: string;
}

export interface SecuritySeen {
    text: string;
    at?: Timestamp;
    /** A setting or a name as it stands on the server. */
    code?: boolean;
}

export interface SecuritySince {
    at: Timestamp;
    /** The first look saw it already, so nobody knows since when it is so. */
    first: boolean;
}

/** The page that changes it, or a command to copy. */
export type SecurityStep = { href: string; label: string } | { say: string; command: string };

export interface SecurityCheck {
    key: string;
    group: SecurityGroup;
    title: string;
    why: string;
    sources: SecuritySource[];
    state: SecurityStanding;
    fact: SecuritySeen | null;
    since: SecuritySince | null;
}

/** One thing to look at, or several of one kind. */
export interface SecurityThing {
    check: string;
    group: SecurityGroup;
    kind: string;
    title: string;
    why: string;
    sources: SecuritySource[];
    since: SecuritySince | null;
    /** The same for all of them. Null when each has its own. */
    step: SecurityStep | null;
    items: Array<{ subject: string; label: string; seen: SecuritySeen[]; step: SecurityStep }>;
}

export interface SecurityAccepted {
    id: PublicId;
    group: SecurityGroup | null;
    title: string;
    reason: string;
    by: string;
    at: Timestamp;
    until: Timestamp;
    /** The last look still saw it. */
    there: boolean;
}

export interface SecurityPicture {
    web: boolean;
    ssh_port: number;
    groups: Record<SecurityGroup, SecurityStanding>;
    /** Open ports besides those that the server needs. */
    ports: Array<{ port: string; accepted: boolean }>;
    more_ports: number;
    sites: Array<{ name: string; favicon_url: string | null }>;
    sites_total: number;
    people: Array<{ name: string; used_at: Timestamp | null }>;
    people_total: number;
    /** Such as `PHP 8.4`. */
    programs: string[];
    updated_at: Timestamp | null;
    backup_at: Timestamp | null;
    tested_at: Timestamp | null;
    /** False when no site has a database. */
    backups: boolean;
}

export interface SecurityReport {
    /** The version that the server's agent needs. Null when it can answer. */
    agent_needed: string | null;
    looked_at: Timestamp | null;
    /** The first look, before which nobody knows how it was. */
    watched_since: Timestamp | null;
    /** A person asked, and the server has not answered yet. */
    looking: boolean;
    /** The last try that got no answer. */
    failed_at: Timestamp | null;
    /** The answer is too old to call anything fine. */
    old: boolean;
    count: number;
    unread: number;
    /** Null for a person who may not manage the server. */
    detail: {
        checks: SecurityCheck[];
        things: SecurityThing[];
        accepted: SecurityAccepted[];
        picture: SecurityPicture;
    } | null;
}

export interface SecurityFleetServer {
    id: PublicId;
    name: string;
    provider: string;
    role: ServerRole;
    sites: number;
    supported: boolean;
    looked_at: Timestamp | null;
    old: boolean;
    count: number;
    unread: number;
    groups: Record<SecurityGroup, SecurityStanding> | null;
    /** The same groups in words, while there are few servers. */
    rows: Array<{
        group: SecurityGroup;
        state: SecurityStanding;
        title: string | null;
        fact: SecuritySeen | null;
    }> | null;
}

export interface SecurityFleet {
    servers: SecurityFleetServer[];
    things: Array<{
        check: string;
        group: SecurityGroup;
        title: string;
        why: string;
        /** The servers that have it, and how many of it. */
        servers: Array<[PublicId, number]>;
    }>;
    agent_needed: string;
}
