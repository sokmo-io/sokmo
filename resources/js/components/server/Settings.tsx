import { Link, router } from '@inertiajs/react';

import { Card, CardHeader } from '@/components/Card';
import { ProviderChip } from '@/components/icons/Chips';
import { StepChecklist, type ChecklistItem } from '@/components/Steps';
import { Switch } from '@/components/Switch';
import { visitToast } from '@/components/Toast';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { VisitorsCard } from '@/components/visitors/VisitorsCard';
import type { ServerShowPageProps } from '@/types/pages';

import { AlertLimits } from './AlertLimits';
import { InfoRow, Summary } from './bits';
import { EditServer, ServerProject, useServerProject } from './EditServer';
import { RemoveServer } from './RemoveServer';

export function Settings({ page, setup }: { page: ServerShowPageProps; setup: ChecklistItem[] }) {
    const {
        server,
        sites,
        databases = [],
        metric_limits: limits,
        visitors,
        logins_elsewhere: logins,
        can_manage: manage,
    } = page;
    const project = useServerProject(server);
    function changeNewSites(allowed: boolean) {
        router.put(
            `/servers/${server.id}/new-sites`,
            { allowed },
            {
                preserveScroll: true,
                ...visitToast({ loading: 'Saving…', failed: 'Couldn’t save the setting. Try again.' }),
            },
        );
    }
    return (
        <>
            <Card as="section" aria-labelledby="about-title">
                <CardHeader id="about-title" title="This server" icon="server" />
                <dl className="flex flex-col divide-y divide-line-muted border-t border-line">
                    <InfoRow label="Provider" action={manage && <EditServer server={server} size="sm" />}>
                        {server.provider ? (
                            <span className="flex items-center gap-1.5">
                                <ProviderChip provider={server.provider} />
                            </span>
                        ) : (
                            <Unknown label="Not known" />
                        )}
                    </InfoRow>
                    {server.created_at && (
                        <InfoRow label="Added">
                            <Time at={server.created_at} mode="date" focusable />
                        </InfoRow>
                    )}
                    {project && (
                        <InfoRow
                            label="Project"
                            action={manage && <ServerProject key={server.id} server={server} manage row />}
                        >
                            <Link
                                href={`/projects/${project.id}`}
                                className="tap-compact text-fg hover:underline [overflow-wrap:anywhere]"
                            >
                                {project.name}
                            </Link>
                        </InfoRow>
                    )}
                    {server.runs_panel && manage && (
                        <InfoRow
                            label="New sites"
                            action={
                                <Switch
                                    aria-label="New sites on this server"
                                    aria-describedby="new-sites-help"
                                    checked={server.new_sites !== false}
                                    onCheckedChange={changeNewSites}
                                />
                            }
                        >
                            <span id="new-sites-help">
                                {server.new_sites === false
                                    ? 'Off. This server is kept for Sokmo. Sites already here keep running.'
                                    : 'On. Turn this off to keep the server for Sokmo. Sites already here keep running.'}
                            </span>
                        </InfoRow>
                    )}
                </dl>
            </Card>
            {visitors && (
                <VisitorsCard key={`visitors-${server.id}`} server={server} visitors={visitors} manage={manage} />
            )}
            {manage && limits && <AlertLimits key={server.id} id={server.id} limits={limits} />}
            {setup.length > 0 && (
                <Card as="section" aria-label="Setup steps">
                    <details className="group">
                        <Summary>
                            Setup steps
                            <span className="nums ml-auto text-[12px] font-normal text-fg-muted">
                                {setup.filter((step) => step.state === 'ok' || step.state === 'skipped').length}/
                                {setup.length} done
                            </span>
                        </Summary>
                        <div className="border-t border-line">
                            <StepChecklist items={setup} waterfall />
                        </div>
                    </details>
                </Card>
            )}
            {manage && <RemoveServer server={server} sites={sites} databases={databases.length} logins={logins} />}
        </>
    );
}
