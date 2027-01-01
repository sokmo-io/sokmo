import type { ServerLists } from './pages';
import type {
    DatabaseKind,
    FleetCountsProp,
    Id,
    PublicId,
    Runtime,
    ServerMarks,
    ServerProvider,
    ServerRole,
    ServerStatus,
    Timestamp,
} from './models';

/** The fleet's overall state: ok = every site up, deploying = a deploy is running,
 * failing = a site is down or a server failed, recovered = rolled back in the last 30 min,
 * unchecked = nobody knows, because the checks of a site stopped. */
export type FleetOverall = 'ok' | 'deploying' | 'failing' | 'recovered' | 'unchecked';

export interface AuthUser {
    id: Id;
    name: string;
    email: string;
}

export interface Team {
    id: PublicId;
    name: string;
}

export type TeamRole = 'owner' | 'admin' | 'deployer' | 'viewer';
/** A role as a row has it. `unknown` is one that only a newer version of Sokmo knows: it allows nothing. */
export type SavedRole = TeamRole | 'unknown';

/** A team the user belongs to, for the team switcher. */
export interface TeamOption extends Team {
    role: SavedRole;
}

export interface FlashMessages {
    success?: string | null;
    /** Work that was only queued, and where to follow it. */
    started?: string | null;
    /** Something to know. Nothing failed. */
    info?: string | null;
    error?: string | null;
    /** A new access token's plain text, shown once after it is created. */
    token?: string | null;
    /** Two-factor recovery codes, sent once right after two-factor sign-in is turned on. */
    recovery_codes?: string[] | null;
    /** A webhook channel's signing secret, sent once after it is made or rotated. */
    secret?: string | null;
    /** The delivery of the test message that was just asked for. */
    test_delivery?: number | null;
    /** The link of an invitation, sent once right after it is made. */
    invitation?: NewInvitation | null;
    /** Servers that share databases with the ones a refused move left behind. */
    linked_servers?: Project[] | null;
    /** A database program that somebody asked to start and that does not take connections yet. */
    not_started?: NotStarted | null;
}

export interface NotStarted {
    kind: DatabaseKind;
    /** It runs already, and may still repair its data. */
    starting: boolean;
    /** The last lines of its log that say why, without secrets. */
    log: string[];
}

export interface NewInvitation {
    email: string;
    link: string;
    emailed: 'sent' | 'failed' | 'not_set_up';
}

/** A site the command palette can jump to or deploy. */
export interface PaletteSite {
    project_id?: PublicId;
    id: PublicId;
    name: string;
    domain: string;
    runtime: Runtime;
    favicon_url?: string;
    status?: string;
    server_id?: PublicId;
    /** The serving release, for "Copy the SHA of …". */
    release_sha?: string | null;
}

export interface PaletteServer {
    project_id?: PublicId;
    id: PublicId;
    name: string;
    provider: ServerProvider;
    role?: ServerRole;
    status?: ServerStatus;
    open_alerts?: string[];
    marks?: ServerMarks;
    /** The pages it has besides those of every server. */
    lists?: ServerLists;
    /** It is set up, but the last checks could not reach it. */
    unreachable?: boolean;
    /** For "Copy the IP of …" and the SSH command. */
    ip_address?: string;
    ssh_port?: number;
}

/** Every site and server of the current team, from GET /search. */
export interface PaletteIndex {
    team: PublicId;
    sites: PaletteSite[];
    servers: PaletteServer[];
}

export type FirstRunKey = 'security' | 'server' | 'github' | 'site' | 'deploy' | 'notifications' | 'storage';

export interface FirstRunStep {
    runs_panel?: boolean;
    key: FirstRunKey;
    state: 'todo' | 'blocked' | 'running' | 'failed' | 'done';
    optional: boolean;
    /** The person's role lets them do it. */
    allowed: boolean;
    /** Begun, and waiting for a person to finish it. */
    started: boolean;
    /** Where to do it or watch it; left out when the person can do neither. */
    href?: string;
    /** The server or site it is about. */
    id?: PublicId;
    name?: string;
}

export interface FirstRun {
    hidden: boolean;
    next: FirstRunKey | null;
    steps: FirstRunStep[];
    /** Owners and admins, for someone whose role does not cover every step. */
    managers?: string[];
}

/** Props the backend shares with every page (HandleInertiaRequests::share). */
export interface Project {
    id: PublicId;
    name: string;
}

/** The security problems of the running panel. */
export interface PanelSecurity {
    problems: string[];
    /** A version that closes them, by a checked signature. The one on offer can be newer. */
    closed_by: string;
    /** GitHub shows no release that closes them any more. */
    gone: boolean;
}

export interface SharedProps {
    /** A panel to look around in: nothing can be changed. */
    demo?: boolean;
    /** The way to a first live deploy, or null once a deploy is live. */
    first_run?: FirstRun | null;
    projects?: Project[];
    panel_version?: string;
    /** An update of the panel waits or runs: new deploys and setups wait for it. */
    panel_updating?: boolean;
    /** A newer panel release, only for the panel's owner and until they dismiss it. */
    panel_release?: {
        /** Null when only the security problems are left to say. */
        version: string | null;
        /**
         * Not hidden for good by a dismissal: `later` until tomorrow. `looks` is whether the panel looks for
         * a release by itself.
         */
        security: (PanelSecurity & { later: boolean; looks: boolean }) | null;
    } | null;
    auth: { user: AuthUser | null };
    team: Team | null;
    /** Every team the user belongs to, by name. */
    teams?: TeamOption[];
    /** `overall` is derived from `counts` on the backend. */
    fleet: {
        overall: FleetOverall;
        counts?: FleetCountsProp | null;
        /** Set when no site of the team is checked any more. */
        checks_stopped?: { since: Timestamp | null };
    };
    request_id?: string | null;
}
