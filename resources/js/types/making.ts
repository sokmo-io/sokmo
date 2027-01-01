import type { SokmoBefore } from './sokmoBefore';
import type {
    DatabaseKind,
    FoundProgram,
    PublicId,
    ServerDetail,
    ServerReading,
    ServerStatus,
    StepStatus,
    Timestamp,
    WebServer,
} from './models';
import type { Use } from './pages';

/** A database program that a new pair of servers can have. */
export interface PairDatabase {
    kind: DatabaseKind;
    suggested: string;
    versions: { version: string; until: string }[];
    /** The smallest server it fits on. */
    least_memory_mb: number;
}

/** A server in Sokmo that can be half of a new pair. */
export interface PairServer {
    id: PublicId;
    name: string;
    project_id: PublicId;
    /** It keeps databases and nothing else, so it is no app server. */
    keeps: boolean;
    provider: string;
    region: string | null;
    ip_address: string;
    memory: Use | null;
    storage: Use | null;
    web_server: WebServer;
    sites: number;
    program: DatabaseKind;
    version: string;
}

export interface MakingStep {
    /** Such as `firewall`, or the program that it installs. */
    key: string;
    label: string;
    status: StepStatus;
    /** Only while it runs. */
    started_at?: Timestamp;
    duration_ms?: number;
}

export interface MakingServer {
    id: PublicId;
    name: string;
    status: ServerStatus;
    web_server: WebServer;
    region: string | null;
    steps: MakingStep[];
    /** Why it stopped. The other server goes on. */
    failure: {
        /** What to try again. */
        part: 'droplet' | 'setup';
        message: string;
        detail: string | null;
        /** DigitalOcean may bill for a droplet. */
        may_still_run: boolean;
        /** The number of the droplet at `url` that only looks like this server, so a person says what it is. */
        similar: number | null;
        url: string | null;
        /** What a new token needs, when only a new token helps. */
        scopes: string[] | null;
    } | null;
    /** It waits for a person, who has to look at its page. */
    waits_for_you: boolean;
    /** Sokmo ordered it at DigitalOcean. Any other one has a command. */
    droplet: boolean;
    provider: string;
    ip_address: string;
    ssh_port: number;
    size_label: string;
    os_version: string | null;
    /** Sites that run on it already. */
    sites: number;
    connection?: NonNullable<ServerDetail['connection']>;
    /** What ran there before Sokmo, while somebody has to say what happens to it. */
    question?: {
        before?: SokmoBefore;
        programs: FoundProgram[];
        /** This PostgreSQL takes the place of the MySQL or MariaDB that the server was to get. */
        postgresql: number | null;
        /** An old database that the app server can go on using. */
        keep?: {
            ports: number[];
            app: string;
            /** Whether Sokmo knows the address of the app server. */ known: boolean;
        };
    };
    reading?: ServerReading;
}

/** An app server and a database server on their way. */
export interface MakingPair {
    id: PublicId;
    state: 'making' | 'testing' | 'connected' | 'failed' | 'unknown';
    problem: 'database' | 'agent' | 'app_agent' | 'server' | 'firewall' | 'unreachable' | 'panel' | 'unknown' | null;
    message: string | null;
    detail: string | null;
    /** What the test went over. */
    network: 'private' | 'encrypted' | 'unknown' | null;
    /** Whether DigitalOcean put both in one private network, once it has said so. */
    shares_network: boolean | null;
    /** The firewall is open for the test. */
    open: boolean;
    /** Sokmo lost the database server during the installation, and waits for it. */
    unclear?: boolean;
    /** Another test may find a private network by now. */
    can_test_again: boolean;
    kind: DatabaseKind;
    version: string;
    app: MakingServer;
    database: MakingServer;
}
