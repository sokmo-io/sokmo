import { useEffect } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EnvironmentStep } from '@/components/first-deploy/EnvironmentStep';
import { Step } from '@/components/first-deploy/Step';
import { BuildActions, BuildFound, buildStep, useFirstBuild } from '@/components/FirstBuild';
import { DnsAnswer, useLookup, type Answer } from '@/components/SiteSource';
import type { BeforeFirstDeploy, SiteDetail } from '@/types/models';

interface FirstDeployProps {
    site: SiteDetail;
    /** The names in its environment. */
    keys: string[];
    before?: BeforeFirstDeploy | null;
    canManage: boolean;
    canDeploy: boolean;
    onEnvironment: () => void;
    onDeploy: () => void;
}

/** What is left before the site answers. It takes the place of the health tiles until the first deploy. */
export function FirstDeploy({ site, keys, before, canManage, canDeploy, onEnvironment, onDeploy }: FirstDeployProps) {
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
    const onGitHub = site.builds_on === 'github';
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
                            : setup === 'unknown'
                              ? 'Its status is unknown.'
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
                <EnvironmentStep
                    // Another file or other keys are another question, and an answer to the old one is dropped.
                    key={JSON.stringify([site.id, site.repository, site.branch, keys])}
                    site={site}
                    keys={keys}
                    before={before}
                    canManage={canManage}
                    onEnvironment={onEnvironment}
                />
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
                    {site.builds_on === 'unknown'
                        ? 'Where it is built · Unknown. Update Sokmo before deploying.'
                        : ready
                          ? `Press it once. After that, a push to ${site.branch ?? 'your branch'} goes live by itself.`
                          : 'Possible once the setup is done.'}
                </Step>
            </ol>
        </Card>
    );
}
