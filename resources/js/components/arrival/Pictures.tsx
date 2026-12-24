import type { ReactNode } from 'react';

import { Network, Server, User } from '@/components/icons';
import { BrandMark } from '@/components/icons/Chips';
import { SiteMark } from '@/components/SiteMark';
import { cn } from '@/lib/cn';
import type { ArrivalWay, InFront, SiteDetail } from '@/types/models';

/** Three visitors who can only be told apart by their address. Addresses from the ranges for examples. */
const visitors = [
    { address: '203.0.113.7', ink: 'text-info-fg' },
    { address: '203.0.113.24', ink: 'text-violet-fg' },
    { address: '2001:db8::5', ink: 'text-accent-fg' },
];
/** What a proxy could have. */
const PROXY = '203.0.113.200';

const chip = 'flex min-w-0 items-center rounded-lg border border-line-strong bg-raised whitespace-nowrap text-fg-2';
const column = 'grid h-(--h) min-w-0 grid-rows-3 items-center';

/** The mark of what visitors reach first. */
export function WayMark({ way, size, className }: { way: ArrivalWay | InFront; size: number; className?: string }) {
    if (way === 'cloudflare') return <BrandMark name="cloudflare" size={size} className={className} />;
    const Glyph = way === 'direct' ? Server : Network;
    return <Glyph size={size} aria-hidden="true" className={cn('shrink-0', className)} />;
}

/** From three heights to the middle, or from the middle to three heights. Each line ends where its chip is. */
function Fan({ out = false, className }: { out?: boolean; className: string }) {
    return (
        <svg viewBox="0 0 40 100" preserveAspectRatio="none" fill="none" className={cn('h-(--h) w-full', className)}>
            <path
                transform={out ? 'matrix(-1 0 0 1 40 0)' : undefined}
                d="M0 16.6667C24 16.6667 16 50 40 50M0 50H40M0 83.3333C24 83.3333 16 50 40 50"
                stroke="currentColor"
                strokeWidth={2}
                vectorEffect="non-scaling-stroke"
            />
        </svg>
    );
}

/** Three visitors go in, one address comes out. For the card, so it is as wide as the card. */
export function OneForAll({
    seen,
    site,
    end,
}: {
    seen: InFront;
    site: SiteDetail;
    /** Where the one address arrives, when that is not the site. */
    end?: { mark: ReactNode; name: string; className: string };
}) {
    const box =
        'flex h-(--h) min-w-0 flex-col items-center justify-center gap-2 rounded-xl border border-line-strong bg-raised px-1.5 @max-[351px]:px-0.5';
    const name =
        'max-w-full truncate text-[12px] leading-[18px] font-medium @min-[540px]:text-[13px] @max-[351px]:text-[11px]';
    return (
        <div aria-hidden="true" className="@container">
            <div
                className={cn(
                    'grid grid-cols-[minmax(0,106px)_20px_72px_minmax(0,1fr)_58px] items-center px-4 pt-3 pb-4 [--h:122px]',
                    '@max-[351px]:grid-cols-[84px_12px_62px_minmax(0,1fr)_46px]',
                    '@min-[540px]:grid-cols-[138px_48px_112px_minmax(0,1fr)_112px] @min-[540px]:pb-[18px] @min-[540px]:[--h:126px]',
                )}
            >
                <div className={column}>
                    {visitors.map(({ address, ink }) => (
                        <span
                            key={address}
                            className={cn(
                                chip,
                                'h-7 gap-[5px] px-[5px] font-mono text-[10.5px] @min-[540px]:h-8 @min-[540px]:gap-[7px] @min-[540px]:px-[9px] @min-[540px]:text-[11.5px] @max-[351px]:justify-center @max-[351px]:text-[10px]',
                            )}
                        >
                            <User size={12} className={cn('shrink-0 @min-[540px]:size-3.5 @max-[351px]:hidden', ink)} />
                            <span className="truncate">{address}</span>
                        </span>
                    ))}
                </div>
                <Fan className="text-fg-subtle" />
                <div className={box}>
                    <WayMark way={seen} size={28} className={seen === 'other' ? 'text-fg-2' : undefined} />
                    <span className={name}>{seen === 'cloudflare' ? 'Cloudflare' : 'Proxy'}</span>
                </div>
                <div className="relative h-(--h)">
                    <span className="absolute inset-x-0 bottom-[calc(50%+7px)] text-center whitespace-nowrap">
                        <span className="block text-[12px] leading-4 font-medium @min-[540px]:text-[13px] @min-[540px]:leading-[18px] @max-[351px]:text-[11px]">
                            1 address
                        </span>
                        <span className="block text-[11px] leading-[14px] text-fg-muted @min-[540px]:text-[12px] @min-[540px]:leading-4 @max-[319px]:hidden">
                            for everybody
                        </span>
                    </span>
                    <span className="absolute inset-x-0 top-[calc(50%-1px)] h-0.5 bg-fg-subtle" />
                </div>
                <div className={cn(box, end?.className)}>
                    {end?.mark ?? <SiteMark site={site} size={26} />}
                    <span className={name} title={end?.name ?? site.name}>
                        {end?.name ?? site.name}
                    </span>
                </div>
            </div>
        </div>
    );
}

/** The way of three visitors through what stands in between, and whom the app sees at the end. */
function Way({ through, apart, proxy }: { through: ArrivalWay | InFront; apart: boolean; proxy?: string }) {
    const small = 'h-6 justify-center text-[11px] sm:h-[26px]';
    const end = cn(chip, small, 'gap-1.5 sm:justify-start sm:px-1.5');
    return (
        <div
            aria-hidden="true"
            className="grid grid-cols-[24px_minmax(8px,1fr)_32px_minmax(8px,1fr)_24px] items-center [--h:80px] sm:grid-cols-[28px_minmax(12px,1fr)_34px_minmax(12px,1fr)_126px] sm:[--h:88px]"
        >
            <div className={column}>
                {visitors.map(({ address, ink }) => (
                    <span key={address} className={cn(chip, small)}>
                        <User size={14} className={ink} />
                    </span>
                ))}
            </div>
            <Fan className={apart ? 'text-success-emphasis' : 'text-fg-subtle'} />
            <span className="grid size-8 place-items-center rounded-lg border border-line-strong bg-raised text-fg-2 sm:size-[34px]">
                <WayMark way={through} size={through === 'cloudflare' ? 20 : 18} />
            </span>
            {apart ? (
                <>
                    <Fan out className="text-success-emphasis" />
                    <div className={column}>
                        {visitors.map(({ address, ink }) => (
                            <span key={address} className={end}>
                                <User size={14} className={cn('shrink-0', ink)} />
                                <span className="truncate font-mono max-sm:hidden">{address}</span>
                            </span>
                        ))}
                    </div>
                </>
            ) : (
                <>
                    <span className="h-0.5 bg-fg-subtle" />
                    <span className={end}>
                        <User size={14} className="shrink-0 text-fg-muted" />
                        <span className="truncate font-mono max-sm:hidden">{proxy ?? PROXY}</span>
                    </span>
                </>
            )}
        </div>
    );
}

interface Outcome {
    through: ArrivalWay | InFront;
    /** Whether the app can tell the visitors apart. */
    apart: boolean;
}

const words = ({ apart }: Outcome) => (apart ? 'Each visitor has their own.' : 'All share one address.');

/** What the app sees now and after saving. When both are the same, it is one picture. */
export function NowAndAfter({ now, after, proxy }: { now: Outcome; after: Outcome; proxy?: string }) {
    if (now.apart === after.apart)
        return (
            <Panel
                good={after.apart}
                className="sm:grid sm:grid-cols-[minmax(0,274px)_minmax(0,1fr)] sm:items-center sm:gap-5"
            >
                <Way {...after} proxy={proxy} />
                <p className="mt-2 text-[12px] leading-4 sm:mt-0 sm:text-[12.5px] sm:leading-[18px]">
                    {after.apart ? 'This way, your app sees the address of each visitor.' : words(after)}
                </p>
            </Panel>
        );
    return (
        <div className="grid grid-cols-2 gap-2 sm:gap-2.5">
            {[now, after].map((outcome, index) => (
                <Panel key={index} good={outcome.apart}>
                    <h3 className="mb-2 text-[12px] leading-4 font-medium text-fg-muted sm:mb-2.5">
                        {index ? 'After' : 'Now'}
                    </h3>
                    <Way {...outcome} proxy={proxy} />
                    <p className="mt-2 text-[12px] leading-4 sm:mt-2.5 sm:text-[12.5px] sm:leading-[18px]">
                        {words(outcome)}
                    </p>
                </Panel>
            ))}
        </div>
    );
}

function Panel({ good, className, children }: { good: boolean; className?: string; children: ReactNode }) {
    return (
        <div
            className={cn(
                'min-w-0 rounded-[10px] border p-2.5 sm:px-3.5 sm:py-3',
                good ? 'border-success-line' : 'border-line',
                className,
            )}
        >
            {children}
        </div>
    );
}
