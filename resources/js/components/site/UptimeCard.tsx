import { Link } from '@inertiajs/react';

import { Button } from '@/components/Button';
import { Card, CardBody, CardHeader } from '@/components/Card';
import { Heatmap } from '@/components/charts';
import { Figure } from '@/components/Figure';
import { formatNumber, plural } from '@/lib/format';
import { GREEN_DAY } from '@/lib/health';
import type { SiteShowPageProps } from '@/types/pages';

export function UptimeCard({
    site,
    uptime_days,
    status_page,
    incident_page,
    outage,
    canManage,
}: Pick<SiteShowPageProps, 'site' | 'uptime_days' | 'status_page' | 'incident_page' | 'outage'> & {
    canManage: boolean;
}) {
    const known = uptime_days.filter(({ percent }) => percent !== null);
    const good = known.filter(({ percent }) => percent! >= GREEN_DAY).length;
    return (
        <Card as="section" aria-labelledby="uptime-title">
            <CardHeader
                id="uptime-title"
                icon="scheduler"
                title="Uptime"
                actions={
                    (status_page || canManage) && (
                        <Link
                            href={status_page ? `/status-pages/${status_page}` : `/status-pages/create?site=${site.id}`}
                            className="text-accent-fg hover:underline"
                        >
                            {status_page ? 'Status page' : 'Create a status page'}
                        </Link>
                    )
                }
            />
            <CardBody>
                {known.length > 0 && (
                    <Figure
                        value={`${formatNumber(good)} of ${plural(known.length, 'day')}`}
                        name={`with ${GREEN_DAY}% or more`}
                        className="pb-3"
                    />
                )}
                <Heatmap
                    flat
                    days={uptime_days}
                    label={`Daily uptime for the last ${plural(uptime_days.length, 'day')} (UTC)`}
                />
                {outage && !outage.answers_since && incident_page && (
                    <div className="mt-3 flex justify-end">
                        <Button size="sm" variant="default" href={`/status-pages/${incident_page}?tell=${site.id}`}>
                            Tell visitors
                        </Button>
                    </div>
                )}
            </CardBody>
        </Card>
    );
}
