import type { DatabasePlace } from '@/components/database/DatabaseChoice';
import { checkUserName, suggestUser } from '@/components/SiteUser';
import type { Runtime, ServerOption } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';

import { chosenDatabase, databaseCard, offeredDatabases, programsFor, suggestedDatabase } from './databaseChoice';
import type { Project } from './findings';
import { isReady, noDatabase, type SiteForm } from './newSite';

interface Facts {
    data: SiteForm;
    /** Its name, for the one of the database. */
    name: string;
    project: Project | null | undefined;
    runtime: Runtime | null;
    server: ServerOption | undefined;
    /** The database server that was chosen, and those that could be. */
    host: NonNullable<SiteCreatePageProps['database_servers']>[number] | undefined;
    database_servers: NonNullable<SiteCreatePageProps['database_servers']>;
    /** Those that the site waits for. No other takes their place. */
    silentHosts: NonNullable<SiteCreatePageProps['database_servers']>;
    newPrograms: SiteCreatePageProps['new_programs'];
    reserved: string[];
}

function databaseOptions({ data, project, runtime, server, silentHosts }: Facts, keeper: Facts['host']) {
    const guest = keeper === server ? undefined : server?.guest_refusals;
    const cards = offeredDatabases(project, runtime).map((one) =>
        databaseCard(
            one,
            keeper && (keeper.databases ?? { programs: [], memory: null, refusals: {} }),
            project,
            guest,
            noDatabase(silentHosts)?.card,
        ),
    );
    // Without a database, another server is only the first of several, so what it has says nothing yet.
    const guessed = data.database === 'none' && keeper !== server;
    const unread = !guessed && !keeper?.databases?.memory;
    const panel = keeper === server && server?.runs_panel;
    const preferred = panel ? cards.filter((card) => card.kind === 'postgresql') : unread ? cards : [];
    const wish = suggestedDatabase(project, runtime, preferred);
    return { cards, wish };
}

/** The database that a new site gets: what somebody chose, and what Sokmo suggests for the rest. */
export function databaseFor(facts: Facts) {
    const { data, name, server, host, database_servers, silentHosts, newPrograms, reserved } = facts;
    const own = server?.role !== 'app';
    const places: DatabasePlace[] = own
        ? ['local', ...(database_servers.length ? ['server' as const] : []), 'none']
        : ['server', 'none'];
    const place = data.database;
    // Without a database the cards still show its usual place, and choosing one goes back to it.
    const usual = silentHosts.length ? undefined : database_servers.find(isReady);
    const keeper = place === 'local' || (place === 'none' && own) ? server : (host ?? usual);
    const { cards, wish } = databaseOptions(facts, keeper);
    const kind = place === 'none' ? null : chosenDatabase(cards, data.database_kind, wish);
    const database = cards.find((card) => card.kind === kind);
    /** Its server has to get the program first. */
    const programs = programsFor(newPrograms, keeper?.databases);
    const installs = database?.state === 'new' ? programs?.find((program) => program.kind === kind) : undefined;
    // Another server can bring another program, and the version of the last one is none of its own.
    const versionHere = installs?.versions.find((one) => one.version === data.database_version);
    const version = installs ? (versionHere?.version ?? installs.suggested) : null;
    const databaseNames = [...(server?.taken_names ?? []), ...((place === 'server' && host?.taken_names) || [])];
    const hasUser = place !== 'none' && kind !== null && kind !== 'sqlite';
    const user = hasUser ? (data.database_user ?? suggestUser(name, databaseNames, reserved, '_')) : null;
    const userError = user ? checkUserName(user, databaseNames, reserved) : undefined;
    // A file has no server of its own.
    const memoryOf = place === 'none' || kind === 'sqlite' ? server : keeper;
    const memory = memoryOf?.databases?.memory;
    return {
        wish,
        place,
        places,
        keeper,
        cards,
        kind,
        program: database?.program,
        chosen: Boolean(database),
        /** Why none can be chosen, when its server does not answer. */
        silence: keeper ? undefined : noDatabase(silentHosts)?.form,
        programs,
        installs,
        version,
        /** Null: it has no user of its own. */
        user,
        userError,
        memoryOf,
        memory,
        hasUser,
        takenNames: databaseNames,
    };
}
