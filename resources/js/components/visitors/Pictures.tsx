import type { ReactNode } from 'react';

import { ArrowRight, Globe, Page, Site, X } from '@/components/icons';
import { cn } from '@/lib/cn';
import { questions } from '@/lib/visitors';
import type { OwnPage, VisitorChoice, VisitorQuestion, VisitorSite } from '@/types/pages';

const line = 'var(--color-line-strong)';
/** The page that visitors are sent to. Blue, so that it is not taken for the site beside it. */
const away = 'var(--color-info-fg)';

function Frame({
    at: [x, y, width, height],
    dashed = false,
    ink = line,
    children,
}: {
    at: [number, number, number, number];
    dashed?: boolean;
    ink?: string;
    children?: ReactNode;
}) {
    const dash = dashed ? '3 3' : undefined;
    return (
        <>
            <rect
                x={x}
                y={y}
                width={width}
                height={height}
                rx={4.5}
                fill="var(--color-raised)"
                stroke={ink}
                strokeDasharray={dash}
            />
            <path d={`M${x} ${y + 9}h${width}`} stroke={ink} strokeDasharray={dash} />
            <path
                d={[5, 9, 13].map((dot) => `M${x + dot} ${y + 4.75}h.01`).join('')}
                stroke="var(--color-fg-subtle)"
                strokeWidth={2}
            />
            {children}
        </>
    );
}

const drawings: Record<VisitorChoice, ReactNode> = {
    page: (
        <Frame at={[0.5, 0.5, 71, 47]}>
            <circle cx={36} cy={20.5} r={4} stroke="var(--color-accent-fg)" strokeWidth={1.5} />
            <path d="M22 31h28" stroke="var(--color-fg-2)" strokeWidth={3} />
            <path d="M27 38h18" stroke="var(--color-fg-subtle)" strokeWidth={2.5} />
        </Frame>
    ),
    site: (
        <Frame at={[0.5, 0.5, 71, 47]}>
            <rect x={6} y={14} width={60} height={13} rx={2.5} fill="#f4682c" />
            <path d="M11 18.5h16M11 22.5h10" stroke="#fff" strokeWidth={2} />
            <rect x={6} y={31} width={17} height={11} rx={2} fill="#5b8def" />
            <rect x={27.5} y={31} width={17} height={11} rx={2} fill="#e9b949" />
            <rect x={49} y={31} width={17} height={11} rx={2} fill="#4fb58c" />
        </Frame>
    ),
    send: (
        <>
            <Frame at={[0.5, 7.5, 25, 33]} dashed />
            <Frame at={[46.5, 7.5, 25, 33]} ink={away}>
                <path d="M51 23h16M51 28h16M51 33h10" stroke={away} strokeWidth={2.5} />
            </Frame>
            <path d="M29 24h13m-4-4 4 4-4 4" stroke={away} strokeWidth={2} strokeLinejoin="round" />
        </>
    ),
    nothing: (
        <Frame at={[0.5, 0.5, 71, 47]} dashed>
            <path d="m31 24 10 10m0-10-10 10" stroke="var(--color-fg-muted)" strokeWidth={2} />
        </Frame>
    ),
};

/** One answer as a small picture, 72 by 48. */
export function AnswerPicture({ answer, className }: { answer: VisitorChoice; className?: string }) {
    return (
        <svg
            viewBox="0 0 72 48"
            fill="none"
            strokeLinecap="round"
            aria-hidden="true"
            className={cn('shrink-0', className ?? 'h-12 w-[72px]')}
        >
            {drawings[answer]}
        </svg>
    );
}

export function SiteIcon({ site, size = 16 }: { site?: VisitorSite; size?: number }) {
    return site?.favicon_url ? (
        <img
            src={site.favicon_url}
            alt=""
            width={size}
            height={size}
            className="shrink-0 rounded-[4px] object-contain"
            style={{ width: size, height: size }}
        />
    ) : (
        <span
            className="grid shrink-0 place-items-center rounded-[4px] bg-raised text-fg-muted"
            style={{ width: size, height: size }}
        >
            <Site size={Math.round(size * 0.7)} aria-hidden="true" />
        </span>
    );
}

export interface Seen {
    question: VisitorQuestion;
    /** What stands in the address field. */
    address: string;
    /** Null is what the web server does while nobody has chosen. */
    answer: VisitorChoice | null;
    site?: VisitorSite;
    to?: string;
    page?: OwnPage | null;
    /** Where the picture of the own page's logo is. */
    logo?: string;
}

const bar = 'h-1 w-[22px] shrink-0 rounded-full bg-line-strong';

/** A few blocks in place of a real page. */
function SomeSite({ name, icon, sent }: { name: string; icon: ReactNode; sent?: boolean }) {
    return (
        <div className="grid min-h-0 grid-rows-[auto_minmax(0,1fr)_auto] gap-2 px-3 pt-[9px] pb-3">
            <div className="flex min-w-0 items-center gap-[7px]">
                {icon}
                <span className="-my-1 min-w-0 flex-1 truncate py-1 text-[12px] leading-4 font-semibold text-fg">
                    {name}
                </span>
                <i className={bar} />
                <i className={bar} />
                <i className={cn(bar, 'max-[360px]:hidden')} />
            </div>
            <div className={cn('flex items-center rounded-md px-3.5', sent ? 'bg-[#3e74d0]' : 'bg-[#f4682c]')}>
                <span className="grid w-[45%] gap-[5px]">
                    <i className="h-[5px] rounded-full bg-white/90" />
                    <i className="h-[5px] w-3/5 rounded-full bg-white/60" />
                </span>
            </div>
            <div className="grid grid-cols-4 gap-2 opacity-70">
                {['bg-[#5b8def]', 'bg-[#e9b949]', 'bg-[#4fb58c]', 'bg-[#b07be0]'].map((colour) => (
                    <i key={colour} className={cn('h-[26px] rounded-[5px]', colour)} />
                ))}
            </div>
        </div>
    );
}

function Message({
    picture,
    title,
    text,
    quiet = false,
    large = false,
}: {
    picture: ReactNode;
    title: string;
    text: string;
    quiet?: boolean;
    large?: boolean;
}) {
    return (
        <div
            className={cn(
                'grid min-h-0 content-center justify-items-center overflow-hidden px-5 text-center text-balance',
                large ? 'py-4' : 'py-1.5',
            )}
        >
            {picture}
            <span
                className={cn(
                    'max-w-full font-semibold [overflow-wrap:anywhere]',
                    large
                        ? 'text-[16px] leading-[22px] sm:text-[20px] sm:leading-7'
                        : 'line-clamp-1 text-[15px] leading-[21px] @min-[640px]:line-clamp-2',
                    quiet ? 'text-fg-2' : 'text-fg',
                )}
            >
                {title}
            </span>
            {text && (
                <span
                    className={cn(
                        'mt-0.5 max-w-full text-[12.5px] leading-[18px] whitespace-pre-line text-fg-muted [overflow-wrap:anywhere]',
                        large ? 'sm:max-w-[320px] sm:text-[13.5px] sm:leading-5' : 'line-clamp-2',
                    )}
                >
                    {text}
                </span>
            )}
        </div>
    );
}

function Screen({ seen, large }: { seen: Seen; large: boolean }) {
    const { question, answer, site, to = '', page, logo } = seen;
    const round = 'mb-[9px] grid size-[34px] place-items-center rounded-full';
    const cross = (
        <span className={cn(round, 'border border-dashed border-line-strong text-fg-muted')}>
            <X size={18} aria-hidden="true" />
        </span>
    );
    switch (answer) {
        case 'page': {
            const [title, text] = page ? [page.title, page.text] : questions[question].standard;
            const picture = logo ? (
                <img
                    src={logo}
                    alt=""
                    className={cn('max-w-[70%] object-contain', large ? 'mb-3 h-10 sm:h-14' : 'mb-[9px] h-[34px]')}
                />
            ) : (
                <span className={cn(round, 'bg-raised text-fg-2')}>
                    <Page size={18} aria-hidden="true" />
                </span>
            );
            return <Message picture={picture} title={title} text={text} large={large} />;
        }
        case 'site':
            return <SomeSite name={site?.name ?? 'Your site'} icon={<SiteIcon site={site} />} />;
        case 'send':
            return (
                <SomeSite
                    sent
                    name={hostOf(to) || 'Your address'}
                    icon={<Globe size={16} aria-hidden="true" className="shrink-0 text-fg-muted" />}
                />
            );
        case 'nothing':
            return (
                <Message
                    quiet
                    picture={cross}
                    title="This page does not open"
                    text="An error of the browser, nothing from you."
                />
            );
        case null:
            return (
                <Message
                    quiet
                    picture={cross}
                    title="This page does not open"
                    text="Visitors are sent to https://, and nothing answers there."
                />
            );
    }
}

const hostOf = (to: string) => to.replace(/^[a-z][a-z0-9+.-]*:\/\//i, '').split(/[/?#]/)[0];

function inWords({ question, answer, site, to = '', page }: Seen): string {
    switch (answer) {
        case 'page': {
            const [title, text] = page ? [page.title, page.text] : questions[question].standard;
            return `a page that says “${title}” ${text}`.trim();
        }
        case 'site':
            return site ? `the site ${site.name}` : 'one of your sites';
        case 'send':
            return to ? `the page at ${to}` : 'the page at your address';
        case 'nothing':
            return 'an error of their browser';
        case null:
            return 'an error of their browser, after they were sent to https://';
    }
}

/** The browser of a visitor, with what comes out. */
export function VisitorWindow({ seen, large = false, className }: { seen: Seen; large?: boolean; className?: string }) {
    const { address, answer, to } = seen;
    const target = answer === 'send' && to ? to : null;
    return (
        <div
            role="img"
            aria-label={`Visitors see ${inWords(seen)}`}
            className={cn(
                'flex flex-col overflow-hidden rounded-[10px] border border-line-strong bg-inset',
                className ?? 'h-[176px]',
            )}
        >
            <div className="flex h-[34px] shrink-0 items-center gap-[5px] border-b border-line-strong bg-raised px-2.5">
                {[0, 1, 2].map((dot) => (
                    <i key={dot} className="size-[7px] shrink-0 rounded-full bg-line-strong" />
                ))}
                <span className="ml-[7px] flex h-[22px] min-w-0 flex-1 items-center gap-1.5 rounded-md bg-inset px-[9px] font-mono text-[12px] leading-[22px] text-fg">
                    {target ? (
                        <>
                            <span className="max-w-1/2 shrink-0 truncate text-fg-muted">{address}</span>
                            <ArrowRight size={12} aria-hidden="true" className="shrink-0 text-fg-muted" />
                            <span className="min-w-0 truncate text-accent-fg">{target}</span>
                        </>
                    ) : (
                        <>
                            <Globe size={12} aria-hidden="true" className="shrink-0 text-fg-muted" />
                            <span className="truncate">{address}</span>
                        </>
                    )}
                </span>
            </div>
            <div key={answer} className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)] motion-safe:animate-fade-in">
                <Screen seen={seen} large={large} />
            </div>
        </div>
    );
}
