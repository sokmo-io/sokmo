import { Link } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { BuildActions, BuildFound, buildStep, useFirstBuild } from '@/components/FirstBuild';
import { Plus } from '@/components/icons';
import { DnsAnswer, useLookup, type Answer } from '@/components/SiteSource';
import { StepIcon, type StepState } from '@/components/Steps';
import { formatNumber, plural } from '@/lib/format';
import { siteTabHref } from '@/lib/siteParts';
import type { SiteDetail } from '@/types/models';

interface FirstDeployProps {
    site: SiteDetail;
    /** The names in its environment. */
    keys: string[];
    canManage: boolean;
    canDeploy: boolean;
    onEnvironment: () => void;
    onDeploy: () => void;
}

/** What is left before the site answers. It takes the place of the health tiles until the first deploy. */
export function FirstDeploy({ site, keys, canManage, canDeploy, onEnvironment, onDeploy }: FirstDeployProps) {
    const setup = site.setup_status ?? 'ok';
    const ready = setup === 'ok';
    // The panel answers this for the people who may create sites.
    const query =
        canManage && site.server_id
            ? 'dns?' + new URLSearchParams({ server_id: site.server_id, domain: site.domain })
            : null;
    const dns = useLookup<Answer>(query);
    const { retry } = dns;
    useEffect(() => {
        if (!query) return;
        window.addEventListener('focus', retry);
        return () => window.removeEventListener('focus', retry);
    }, [query, retry]);
    const points = dns.data?.status === 'matches';
    const onGitHub = site.builds_on !== 'server';
    // The panel answers this for the people who may deploy.
    const build = useFirstBuild(onGitHub && canDeploy ? site.id : null);

    return (
        <Card as="section" aria-labelledby="first-deploy-title">
            <CardHeader id="first-deploy-title" title={`Get ${site.name} online`} icon="rocket" />
            <ol className="divide-y divide-line border-t border-line">
                <Step
                    state={ready ? 'ok' : setup}
                    title={ready ? `Set up on ${site.server_name ?? 'the server'}` : 'Set up the site'}
                >
                    {setup === 'running'
                        ? 'Sokmo is working on it.'
                        : setup === 'pending'
                          ? 'Not started yet.'
                          : setup === 'failed'
                            ? 'It stopped. The reason is above.'
                            : null}
                </Step>
                {onGitHub && (
                    <Step
                        state={buildStep(build)}
                        title="Build file on GitHub"
                        action={canDeploy && <BuildActions {...build} canManage={canManage} />}
                    >
                        {canDeploy ? (
                            <BuildFound {...build} canManage={canManage} />
                        ) : (
                            'GitHub builds your app with a file in the repository.'
                        )}
                    </Step>
                )}
                <Step
                    state="pending"
                    title="Environment"
                    action={
                        canManage && (
                            <Button size="sm" variant="default" onClick={onEnvironment}>
                                Open environment
                            </Button>
                        )
                    }
                >
                    {keys.length > 0 ? `${plural(keys.length, 'key')} set. ` : ''}
                    {canManage ? (
                        // Another file or other keys are another question, and an answer to the old one is dropped.
                        <Asked key={JSON.stringify([site.id, site.repository, site.branch, keys])} siteId={site.id} />
                    ) : (
                        UNKNOWN
                    )}
                </Step>
                <Step
                    state={points ? 'ok' : 'pending'}
                    title="Domain"
                    action={
                        (dns.data || dns.error) &&
                        !points && (
                            <Button size="sm" variant="default" onClick={retry} loading={dns.loading}>
                                Check again
                            </Button>
                        )
                    }
                >
                    {points ? (
                        `${site.domain} points to this server.`
                    ) : dns.data ? (
                        <DnsAnswer answer={dns.data} />
                    ) : dns.loading ? (
                        'Checking DNS…'
                    ) : (
                        `${site.domain} must point to ${site.server_ip ?? 'this server'}.`
                    )}
                </Step>
                <Step
                    state="pending"
                    title="First deploy"
                    action={
                        canDeploy &&
                        ready && (
                            <Button
                                size="sm"
                                icon="rocket"
                                onClick={onDeploy}
                                disabled={site.environment_status === 'pending'}
                            >
                                Deploy now
                            </Button>
                        )
                    }
                >
                    {ready
                        ? `${site.builds_on === 'server' ? 'Builds the newest commit' : 'Ships the latest build'} of ${site.branch ?? 'your branch'}. A push there deploys by itself too.`
                        : 'Possible once the setup is done.'}
                </Step>
            </ol>
        </Card>
    );
}

/** What `.env.example` has without a value and the site does not have. No names without such a file. */
interface AskedNames {
    names: string[] | null;
    more: number;
}

const UNKNOWN = 'Add what your app needs, like mail or payment keys. Sokmo can’t know which ones are missing.';

/** Longer than the panel waits for GitHub. */
const WAIT = 12_000;

/** A value can also have a default in the code, so no name is called missing. */
function Asked({ siteId }: { siteId: string }) {
    const [late, setLate] = useState(false);
    const { data, loading } = useLookup<AskedNames>(late ? null : `/sites/${siteId}/environment/asked`);
    useEffect(() => {
        if (!loading) return;
        const timer = window.setTimeout(() => setLate(true), WAIT);
        return () => window.clearTimeout(timer);
    }, [loading]);
    if (loading) return 'Reading .env.example…';
    if (!data?.names) return UNKNOWN;
    const { names, more } = data;
    if (names.length === 0)
        return 'Sokmo found no other empty key in .env.example. It did not look at names that begin like Laravel’s own, such as APP_ or MAIL_.';
    return (
        <>
            {names.length === 1
                ? 'Only you know this one from .env.example. It may be optional.'
                : 'Only you know these from .env.example. Some may be optional.'}
            <ul
                aria-label="Keys to add"
                className="mt-2 flex flex-wrap items-center gap-1.5 pointer-coarse:mb-1 pointer-coarse:gap-y-3"
            >
                {names.map((name) => (
                    <li key={name} className="max-w-full min-w-0">
                        <Link
                            href={`${siteTabHref(siteId, 'environment')}?key=${name}`}
                            aria-label={`Add ${name}`}
                            className="ui-press flex min-h-[26px] items-center gap-1.5 rounded-md border border-line-strong/70 bg-subtle py-1 pr-2.5 pl-2 font-mono text-[11.5px] leading-4 text-fg hover:border-line-strong hover:bg-raised pointer-coarse:min-h-8! light:bg-panel light:hover:bg-subtle"
                        >
                            <Plus size={14} className="shrink-0 text-fg-2" />
                            <span className="min-w-0">{name}</span>
                        </Link>
                    </li>
                ))}
                {more > 0 && <li className="px-1">and {formatNumber(more)} more</li>}
            </ul>
        </>
    );
}

const stateLabel: Partial<Record<StepState, string>> = {
    ok: 'Done',
    running: 'Running',
    failed: 'Failed',
    pending: 'To do',
};

function Step({
    state,
    title,
    action,
    children,
}: {
    state: StepState;
    title: string;
    action?: ReactNode;
    children?: ReactNode;
}) {
    return (
        <li className="flex flex-wrap items-start gap-x-3 gap-y-2 px-4 py-3">
            <StepIcon state={state} className="mt-[3px]" />
            <div className="min-w-0 flex-[1_1_16rem] text-ui">
                <h3 className="font-medium text-fg">
                    {title}
                    <span className="sr-only">: {stateLabel[state]}</span>
                </h3>
                {children && <div className="text-fg-muted [overflow-wrap:anywhere]">{children}</div>}
            </div>
            {action && <div className="ml-auto flex flex-wrap justify-end gap-2 empty:hidden">{action}</div>}
        </li>
    );
}
