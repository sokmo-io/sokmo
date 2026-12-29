import { Banner } from '@/components/Banner';
import type { GlyphComponent } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { calendarDay } from '@/lib/format';
import type { SiteDetail } from '@/types/models';

const Laravel: GlyphComponent = () => <PartMark part="laravel" size={16} />;

/** The live version of Laravel gets its last security fixes soon, or gets none any more. Sokmo only says so. */
export function LaravelSecurity({ site }: { site: Pick<SiteDetail, 'laravel_major' | 'laravel_support'> }) {
    const { laravel_major: major, laravel_support: support } = site;
    if (!major || !support || support.state === 'supported') return null;
    const newer = support.newer ? `Laravel ${support.newer}` : 'a newer version of Laravel';
    const day = calendarDay(support.until);
    const ended = support.state === 'ended';
    return (
        <Banner
            tone={ended ? 'warn' : 'info'}
            icon={Laravel}
            folded
            title={
                ended
                    ? `Laravel ${major} gets no security fixes any more.`
                    : `Laravel ${major} gets security fixes until ${day}.`
            }
            detail={
                <p className="text-[12.5px] leading-snug text-fg-2">
                    {ended
                        ? `The last day was ${day}. Sokmo does not stop the site. Update the app to ${newer} and deploy it.`
                        : `Plan the update to ${newer} by then. Nothing changes by itself.`}
                </p>
            }
        />
    );
}
