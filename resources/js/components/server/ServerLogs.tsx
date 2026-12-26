import { Link } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { EmptyState } from '@/components/EmptyState';
import { BrandMark, PartMark } from '@/components/icons/Chips';
import { Logo } from '@/components/Logo';
import { Picker, type PickOption } from '@/components/Picker';
import { SiteMark } from '@/components/SiteMark';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useUrlState } from '@/hooks/useUrlState';
import { cn } from '@/lib/cn';
import { tabHref } from '@/lib/serverParts';
import { siteStatus } from '@/lib/status';
import { forgetLine, LogsPanel, StreamView } from '@/pages/Sites/Logs';
import type { SiteUnit } from '@/types/models';
import type { ServerLogName, ServerLogs as Logs, ServerShowPageProps } from '@/types/pages';

import { InlineCode } from './bits';

interface Source {
    label: string;
    icon: ReactNode;
    about: string;
}

/** The logs of the server itself, each with a sentence about what is in it. */
function ownSources(webServer: string | null | undefined): Record<ServerLogName, Source> {
    const web = webServer === 'nginx' ? 'Nginx' : 'Caddy';
    return {
        'web-server': {
            label: web,
            icon: <BrandMark name={web.toLowerCase()} />,
            about: `Errors and certificates of ${web}, the web server. Visits are not in it.`,
        },
        postgresql: {
            label: 'PostgreSQL',
            icon: <PartMark part="postgresql" />,
            about: 'Errors, slow queries and restarts of PostgreSQL.',
        },
        mysql: {
            label: 'MySQL',
            icon: <PartMark part="mysql" />,
            about: 'Errors, warnings and restarts of MySQL.',
        },
        mariadb: {
            label: 'MariaDB',
            icon: <PartMark part="mariadb" />,
            about: 'Errors, warnings and restarts of MariaDB.',
        },
        system: {
            label: 'System',
            icon: <BrandMark name="ubuntu" />,
            about: 'Crashes, full memory, restarts and updates of Ubuntu.',
        },
        agent: {
            label: 'Sokmo agent',
            icon: <Logo size={16} wordmark={false} />,
            about: 'What the Sokmo agent did, and each thing the panel asked it to do.',
        },
    };
}

type Problem = NonNullable<Logs['problem']>;

/** Where the page begins: at the newest problem, or at the first log. */
function firstOf({ problem, sources }: Logs) {
    if (!problem) return { source: sources[0] as string, process: 'web' };
    if (!problem.site_id) return { source: 'agent', process: 'web' };
    const process = { site_down: 'web', worker_failed: 'worker', scheduler_stopped: 'scheduler' } as const;
    return {
        source: problem.site_id as string,
        process: problem.kind === 'agent_update_failed' ? 'web' : process[problem.kind],
    };
}

function said({ kind, since }: Problem, site: string) {
    const name = <span className="font-medium [overflow-wrap:anywhere]">{site}</span>;
    const when = <Time at={since} />;
    if (kind === 'site_down')
        return (
            <>
                {name} went down {when}.
            </>
        );
    if (kind === 'worker_failed') return <>A queue worker of {name} failed.</>;
    if (kind === 'scheduler_stopped')
        return (
            <>
                The scheduler of {name} stopped {when}.
            </>
        );
    return <>The last update of the Sokmo agent failed {when}.</>;
}

export function ServerLogs({ page, logs }: { page: ServerShowPageProps; logs: Logs }) {
    const { server, sites } = page;
    useLivePoll(true, 60_000, ['logs', 'sites'], 'pause');
    const [asked, setAsked] = useUrlState('source', '');
    const [process, setProcess] = useUrlState('process', '');
    // A new problem must not take away the log that somebody reads.
    const [first] = useState(() => firstOf(logs));

    const own = ownSources(server.web_server);
    const has = (source: string) => source in own && logs.sources.includes(source as ServerLogName);
    const known = (source: string) => has(source) || sites.some((site) => site.id === source);
    const chosen = known(asked)
        ? { source: asked, process: process || 'web' }
        : known(first.source)
          ? first
          : { source: logs.sources[0] as string, process: 'web' };
    const open = (source: string, next = 'web') => {
        forgetLine();
        setAsked(source);
        setProcess(next);
    };

    const site = sites.find(({ id }) => id === chosen.source);
    const source = site ? null : own[chosen.source as ServerLogName];
    const options: PickOption[] = [
        ...logs.sources.map((name) => ({
            value: name,
            label: own[name].label,
            icon: own[name].icon,
            group: 'This server',
        })),
        ...sites.map((one) => siteOption(one)),
    ];
    const picker = (
        <Picker
            label="Log"
            size="bar"
            value={chosen.source}
            options={options}
            onChange={open}
            searchPlaceholder="Find a site or a log"
            className={cn('sm:w-60 sm:flex-none xl:w-80', site ? 'max-sm:basis-full' : 'max-sm:w-0 max-sm:flex-1')}
        />
    );

    const { problem } = logs;
    const at = problem && firstOf(logs);
    const isOpen = at?.source === chosen.source && at.process === chosen.process;
    const troubled = problem?.site_id && sites.find(({ id }) => id === problem.site_id);
    return (
        <div className="flex min-w-0 flex-col gap-3.5">
            <div className="flex min-w-0 flex-col gap-1.5 text-ui">
                {problem && at && (troubled || !problem.site_id) && (
                    <p className="flex items-baseline gap-2 text-fg">
                        <StatusMark tone={problem.kind === 'site_down' ? 'bad' : 'warn'} />
                        <span className="min-w-0">
                            {said(problem, troubled ? troubled.name : '')}{' '}
                            {isOpen ? (
                                'This is its log.'
                            ) : (
                                <button
                                    type="button"
                                    className="tap-compact text-accent-fg hover:underline"
                                    onClick={() => open(at.source, at.process)}
                                >
                                    Open its log
                                </button>
                            )}
                        </span>
                    </p>
                )}
                {!isOpen && (
                    <p className={cn('text-fg-muted', problem && 'max-sm:hidden')}>
                        {source ? (
                            source.about
                        ) : (
                            <>
                                What the app wrote.{' '}
                                <Link
                                    href={`/sites/${site?.id}`}
                                    className="tap-compact text-accent-fg hover:underline"
                                >
                                    Open the site
                                </Link>
                            </>
                        )}
                    </p>
                )}
            </div>
            {site ? (
                <LogsPanel
                    key={site.id}
                    siteId={site.id}
                    name={site.name}
                    source={chosen.process}
                    streams={logs.sites_live}
                    lead={picker}
                    server={`/servers/${server.id}`}
                    onSourceChange={(next) => open(site.id, next)}
                />
            ) : (
                source && (
                    <section aria-label={`${source.label} log`} className="flex w-full min-w-0 flex-col gap-3.5">
                        {logs.agent_needed ? (
                            <>
                                <div className="flex">{picker}</div>
                                <OlderAgent page={page} needed={logs.agent_needed} hasSites={sites.length > 0} />
                            </>
                        ) : (
                            <StreamView
                                key={chosen.source}
                                base={`/servers/${server.id}`}
                                name={server.name}
                                source={chosen.source}
                                label={source.label}
                                missing={`${source.label} is not installed on this server.`}
                                place="server"
                                lead={picker}
                            />
                        )}
                    </section>
                )
            )}
        </div>
    );
}

function siteOption(site: SiteUnit): PickOption {
    return {
        value: site.id,
        label: site.name,
        hint: site.domain,
        icon: <SiteMark site={site} />,
        tone: site.status === 'down' ? siteStatus.down.tone : undefined,
        group: 'Sites',
    };
}

function OlderAgent({ page, needed, hasSites }: { page: ServerShowPageProps; needed: string; hasSites: boolean }) {
    const { server } = page;
    const switched = server.ssh_user === 'sokmo';
    return (
        <EmptyState
            art="servers"
            title="This log needs a newer agent"
            action={
                switched && !server.agent_update_error ? undefined : (
                    <Button icon="ssh-key" href={tabHref(server.id, 'access')}>
                        {switched ? 'See the agent' : 'Switch to the agent'}
                    </Button>
                )
            }
        >
            It needs sokmo-agent <InlineCode>{needed}</InlineCode>
            {server.agent_version && (
                <>
                    , and this server has <InlineCode>{server.agent_version}</InlineCode>
                </>
            )}
            . {switched ? 'Sokmo updates the agent by itself.' : 'Sokmo still signs in to this server as root.'}
            {hasSites && ' You can read the logs of its sites now.'}
        </EmptyState>
    );
}
