import { StatusMark } from '@/components/StatusLed';
import { formatFullDay } from '@/lib/format';
import type { SiteDetail } from '@/types/models';

export function LaravelSecurity({ site }: { site: Pick<SiteDetail, 'runtime' | 'laravel_major' | 'laravel_support'> }) {
    const { laravel_major: major, laravel_support: support } = site;
    if (site.runtime !== 'php' || !major || !support) return null;
    const newer = support.newer ? `Laravel ${support.newer}` : 'a newer version of Laravel';
    const ended = support.state === 'ended';
    return (
        <p className="flex min-w-0 items-start gap-2 text-[13px] leading-5 text-fg-2">
            <span className="grid h-5 place-items-center">
                <StatusMark tone={support.state === 'supported' ? 'ok' : 'warn'} />
            </span>
            <span>
                <b className="font-medium text-fg">Laravel {major}</b>{' '}
                {ended
                    ? `got its last security fixes on ${formatFullDay(support.until)}. Update the app to ${newer} and deploy it.`
                    : `gets security fixes until ${formatFullDay(support.until)}.`}
                {support.state === 'ending' && ` Update the app to ${newer} before then.`}
            </span>
        </p>
    );
}
