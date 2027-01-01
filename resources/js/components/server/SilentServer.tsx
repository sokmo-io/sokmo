import { Link, router } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { providerName } from '@/components/icons/Chips';
import { Reaction, Who } from '@/components/notifications/Outages';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { formatNumber, plural, pluralWord } from '@/lib/format';
import { tabHref } from '@/lib/serverParts';
import { refusesSokmo } from '@/lib/serverState';
import type { ConnectionProblem, ServerDetail } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

/** How long the page waits for the readings of a server that answers again. */
const READINGS_MS = 60_000;

/** What it means, and the one thing to do. */
interface Advice {
    what: ReactNode;
    step: ReactNode;
}

const port = (server: ServerDetail) => server.ssh_port ?? 22;

function AccessTab({ server }: { server: ServerDetail }) {
    return (
        <>
            the{' '}
            <Link href={tabHref(server.id, 'access')} className="tap-compact text-accent-fg hover:underline">
                Access tab
            </Link>
        </>
    );
}

/** For a server with an agent, Sokmo knows the command. */
function PutKeyBack({ server, manage }: { server: ServerDetail; manage: boolean }) {
    if (!manage) return 'An owner or admin can put the key back.';
    return (
        <>
            Put the key back with the command on <AccessTab server={server} />.
        </>
    );
}

function lookAtProvider(server: ServerDetail) {
    const provider = server.provider !== 'custom' && providerName(server.provider);
    return `Check first that it runs${provider ? ` at ${provider}` : ''}, and that its firewall lets Sokmo in on port ${port(server)}.`;
}

/** The panel decides which of them it is, for the alert too. */
const advice: Record<ConnectionProblem, (server: ServerDetail, manage: boolean) => Advice> = {
    host_key: (server) => ({
        what: 'The server shows another host key than the one Sokmo trusts, so Sokmo did not sign in. That happens when a server was rebuilt.',
        step: (
            <>
                Follow the steps on <AccessTab server={server} /> before you trust the new key.
            </>
        ),
    }),
    key_refused: (server, manage) => ({
        what: 'The server answers, but it refuses the SSH key of Sokmo.',
        step: server.key_refused ? (
            <PutKeyBack server={server} manage={manage} />
        ) : (
            <>
                Log in yourself with the command on <AccessTab server={server} />, and check that the user{' '}
                {server.ssh_user} and its key are still there.
            </>
        ),
    }),
    refused: (server) => ({
        what: `The connection on port ${port(server)} was refused.`,
        step: `Check that SSH runs on the server, and that its firewall lets Sokmo in on port ${port(server)}.`,
    }),
    silent: (server) => ({ what: 'No answer came in time.', step: lookAtProvider(server) }),
    unknown: (server) => ({ what: 'The connection failed.', step: lookAtProvider(server) }),
};

function adviceFor(server: ServerDetail, manage: boolean): Advice {
    if (server.runs_panel && (!server.host_key_fingerprint || refusesSokmo(server))) {
        return {
            what:
                server.connection_problem === 'key_refused'
                    ? 'This server refuses the panel’s sign-in.'
                    : 'Sokmo could not verify this server’s identity.',
            step: 'Check the panel installation on this server.',
        };
    }
    if (!server.host_key_fingerprint) {
        return {
            what: 'Sokmo trusts no host key of this server, so it does not sign in.',
            step: 'An owner verifies the key in the card above.',
        };
    }
    if (server.connection_problem === null) {
        return {
            what: 'Its host key was verified after the last check.',
            step: 'The next check shows whether Sokmo can sign in again.',
        };
    }
    return advice[server.connection_problem ?? 'unknown'](server, manage);
}

/** "Check now": whether a check runs, and what came of the one that somebody asked for here. */
export function useServerCheck({ server, reading }: ServerShowPageProps) {
    const [asking, setAsking] = useState(false);
    /** What the page knew when somebody pressed. */
    const [asked, setAsked] = useState<{ away?: string; reading?: string } | null>(null);
    const running = asking || server.check === 'running';
    // The check first says that the server answers, and its readings come some seconds later.
    const reads = asked !== null && !server.unreachable_since && reading?.at === asked.reading;
    useLivePoll(running, 2000, ['server', 'outage']);
    useLivePoll(reads, 3000, ['server', 'reading', 'metrics', 'disk', 'outage', 'updates', 'sites', 'fleet']);
    useEffect(() => {
        if (!reads) return;
        const timer = window.setTimeout(() => setAsked(null), READINGS_MS);
        return () => window.clearTimeout(timer);
    }, [reads]);

    function check() {
        router.post(
            `/servers/${server.id}/checks`,
            {},
            {
                preserveScroll: true,
                onStart: () => setAsking(true),
                onSuccess: () => setAsked({ away: server.unreachable_since, reading: reading?.at }),
                onFinish: () => setAsking(false),
            },
        );
    }
    // Another time without an answer is not the one that somebody asked about.
    const done = !running && server.check !== 'late' && asked !== null && asked.away === server.unreachable_since;
    return { running, check, done };
}

type ServerCheck = ReturnType<typeof useServerCheck>;

function CameOut({ server, done }: { server: ServerDetail; done: boolean }) {
    return (
        <span role="status" className="block">
            {server.check === 'late' && 'The check has not finished yet. Sokmo tries again by itself.'}
            {done && `Checked. ${refusesSokmo(server) ? 'Sokmo still cannot sign in.' : 'It still does not answer.'}`}
        </span>
    );
}

/** Since when, why, how its sites are, and what to do. */
export function SilentDetail({ page, check }: { page: ServerShowPageProps; check: ServerCheck }) {
    const { server, sites, outage } = page;
    const down = sites.filter((site) => site.status === 'down').length;
    const unchecked = sites.some((site) => site.status === 'unchecked' || site.status === 'unknown');
    const { what, step } = adviceFor(server, page.can_manage);
    return (
        <>
            <Time at={server.unreachable_since} mode="datetime" prefix="Since " focusable />. {what}{' '}
            {sites.length > 0 &&
                (down > 0 || !unchecked) &&
                (down > 0
                    ? `${formatNumber(down)} of its ${plural(sites.length, 'site')} ${pluralWord(down, 'is', 'are')} down. `
                    : `${sites.length === 1 ? 'Its site is not' : 'None of its sites is'} down. `)}
            {outage?.kind === 'server' && <Who outage={outage} />}
            <span className="mt-1 block text-fg-2">{step}</span>
            <CameOut server={server} done={check.done} />
        </>
    );
}

/** Null for who can do nothing here, so the card keeps no room for it. */
export function silentActions(page: ServerShowPageProps, check: ServerCheck, canReact: boolean): ReactNode {
    const { server, outage, can_manage: manage } = page;
    const reacts = outage?.kind === 'server' && canReact;
    // Without a host key that it trusts, Sokmo connects to nothing. While a check is late, a press starts no other.
    const checks = manage && Boolean(server.host_key_fingerprint) && server.check !== 'late';
    if (!reacts && !checks) return null;
    return (
        <>
            {checks && (
                <Button
                    icon="refresh"
                    variant="default"
                    loading={check.running}
                    loadingText="Checking"
                    onClick={check.check}
                >
                    Check now
                </Button>
            )}
            {reacts && <Reaction outage={outage} size="md" />}
        </>
    );
}
