import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { HorizonLogo } from '@/components/icons/Logos';
import { Skeleton } from '@/components/Skeleton';
import { StateLine } from '@/components/StateLine';
import { horizonNews } from '@/lib/horizon';
import { siteTabHref } from '@/lib/siteParts';
import type { HorizonChoice, HorizonNow } from '@/types/horizon';
import type { SiteDetail } from '@/types/models';

/** How Laravel Horizon is, on the queue page of a site that has it in the place of its workers. */
export function HorizonCard({
    site,
    choice,
    now,
}: {
    site: SiteDetail;
    choice?: HorizonChoice | null;
    now?: HorizonNow | null;
}) {
    const news = horizonNews(site, choice, now);
    return (
        <Card as="section">
            <CardHeader title="Horizon" icon={HorizonLogo} description="Updates every 15 seconds" />
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3 px-4 pb-4">
                {news ? (
                    <StateLine {...news} />
                ) : (
                    <div role="status" className="grid min-w-0 flex-[1_1_18rem] gap-1">
                        <span className="sr-only">Asking the server…</span>
                        <Skeleton className="w-60 max-w-full" />
                        <Skeleton className="w-80 max-w-full" />
                    </div>
                )}
                {news?.leads && (
                    <Button size="sm" variant="default" href={siteTabHref(site.id, news.leads.to)}>
                        {news.leads.button}
                    </Button>
                )}
            </div>
        </Card>
    );
}
