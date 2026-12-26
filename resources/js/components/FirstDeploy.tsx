import { useEffect, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { BuildActions, BuildFound, buildStep, useFirstBuild } from '@/components/FirstBuild';
import { DnsAnswer, useLookup, type Answer } from '@/components/SiteSource';
import { StepIcon, type StepState } from '@/components/Steps';
import { plural } from '@/lib/format';
import type { SiteDetail } from '@/types/models';

interface FirstDeployProps {
    site: SiteDetail;
    /** Keys in the site's .env. */
    keys: number;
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
                    {keys > 0 ? `${plural(keys, 'key')} set. ` : ''}
                    Add what your app needs, like mail or payment keys. Sokmo can’t know which ones are missing.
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
