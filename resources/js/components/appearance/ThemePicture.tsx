import type { CSSProperties, ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { menuLook, paintOf, type Theme } from '@/lib/theme';

interface Picture {
    theme: Theme;
    /** Somebody made it. */
    own?: boolean;
    /** For a dialog: everything twice as large. */
    large?: boolean;
}

/*
 * A small panel in the real colours of a theme: the same variables as <html> has when the theme is on, set
 * on a box. It reads --s-* itself, because Tailwind's own names are worked out once, on <html>.
 */
function Painted({ theme, own, large, children }: Picture & { children: ReactNode }) {
    const paint = paintOf(theme, own);
    return (
        <span
            aria-hidden="true"
            data-theme={theme.base}
            data-cards={theme.cards}
            data-corners={theme.corners ?? 'normal'}
            data-tone={paint?.tone}
            style={paint?.set as CSSProperties}
            className={cn(
                'block overflow-hidden rounded-md border border-(--s-card-line) bg-(--s-canvas)',
                large && '[zoom:1.8] max-sm:[zoom:1.4]',
            )}
        >
            {children}
        </span>
    );
}

const Words = ({ className }: { className: string }) => <i className={cn('block h-1 rounded-full', className)} />;
/** Its corner is a part of its own: two classes for one thing would leave it to the stylesheet which one counts. */
const Face = ({
    corner = 'rounded-knob!',
    className,
    children,
}: {
    corner?: string;
    className?: string;
    children: ReactNode;
}) => <span className={cn('card-face flex min-w-0 flex-col', corner, className)}>{children}</span>;

const cells = ['bad', 'warn', 'info', ...Array.from({ length: 9 }, () => 'quiet')];
const cellColour: Record<string, string> = {
    bad: 'bg-(--s-cell-bad)',
    warn: 'bg-(--s-cell-warn)',
    info: 'bg-(--s-cell-info)',
    quiet: 'bg-(--s-cell-quiet)',
};
const bars = [38, 62, 46, 80, 58, 92, 70];

/** The menu alone, beside a strip of the page, large enough to read its colours. */
export function MenuPicture(theme: Picture) {
    const look = menuLook(theme.theme);
    return (
        <Painted {...theme}>
            <span className="grid h-[104px] grid-cols-[62%_minmax(0,1fr)]">
                <span
                    data-theme={look?.base}
                    style={look?.set as CSSProperties}
                    className="flex flex-col gap-1.5 border-r border-(--s-line) bg-(--s-menu) px-2 pt-3"
                >
                    <i className="mb-1 block h-1.5 w-1/2 rounded-full bg-(--s-fg)" />
                    <span className="-mx-1 flex h-4 items-center gap-1.5 rounded-sm bg-(--s-accent-muted) px-1">
                        <i className="size-2 shrink-0 rounded-[2px] bg-(--s-accent-fg)" />
                        <Words className="w-1/2 bg-(--s-fg)" />
                    </span>
                    {['w-2/5', 'w-1/2'].map((width) => (
                        <span key={width} className="flex h-3 items-center gap-1.5">
                            <i className="size-2 shrink-0 rounded-[2px] bg-(--s-fg-2)" />
                            <Words className={cn('bg-(--s-fg-2)', width)} />
                        </span>
                    ))}
                </span>
                <span className="flex min-w-0 flex-col p-2 pt-3">
                    <Face className="h-14">{null}</Face>
                </span>
            </span>
        </Painted>
    );
}

/** The menu, the main button, a card with a field and the states, and two smaller cards. */
export function ThemePicture(theme: Picture) {
    const look = menuLook(theme.theme);
    return (
        <Painted {...theme}>
            <span className="grid h-[132px] grid-cols-[24%_minmax(0,1fr)] max-sm:h-[116px]">
                <span
                    data-theme={look?.base}
                    style={look?.set as CSSProperties}
                    className="flex flex-col gap-1 border-r border-(--s-line) bg-(--s-menu) p-1.5"
                >
                    <i className="mb-1.5 block h-1.5 w-3/5 rounded-full bg-(--s-fg)" />
                    <span className="-mx-0.5 flex h-3 items-center gap-1 rounded-[calc(var(--radius-sm)-1px)] bg-(--s-accent-muted) px-0.5">
                        <i className="size-1.5 shrink-0 rounded-[2px] bg-(--s-accent-fg)" />
                        <Words className="w-3/5 bg-(--s-fg)" />
                    </span>
                    {['w-1/2', 'w-3/5', 'w-2/5'].map((width) => (
                        <span key={width} className="flex h-2.5 items-center gap-1">
                            <i className="size-1.5 shrink-0 rounded-[2px] bg-(--s-fg-subtle)" />
                            <Words className={cn('bg-(--s-fg-subtle)', width)} />
                        </span>
                    ))}
                </span>
                <span className="flex min-w-0 flex-col gap-1.5 p-2">
                    <span className="flex items-center justify-between">
                        <i className="block h-1.5 w-2/5 rounded-full bg-(--s-fg)" />
                        <span className="grid h-3 w-7 place-items-center rounded-[calc(var(--radius-sm)-1px)] bg-(--s-accent)">
                            <Words className="h-[3px] w-4 bg-(--s-on-accent)" />
                        </span>
                    </span>
                    <Face className="flex-1 justify-between p-1.5">
                        <span className="flex items-center justify-between gap-2">
                            <Words className="w-1/4 bg-(--s-fg-2)" />
                            <i className="h-2.5 w-2/5 rounded-[calc(var(--radius-sm)-1px)] border border-(--s-control-line) bg-(--s-control)" />
                        </span>
                        <span className="flex gap-[2px]">
                            {cells.map((state, index) => (
                                <i key={index} className={cn('h-2 flex-1 rounded-[1.5px]', cellColour[state])} />
                            ))}
                        </span>
                    </Face>
                    <span className="grid flex-1 grid-cols-2 gap-1.5">
                        <Face className="justify-center gap-1.5 p-1.5">
                            <Words className="w-3/4 bg-(--s-fg-2)" />
                            <i className="block h-px bg-(--s-line)" />
                            <Words className="w-1/2 bg-(--s-accent-fg)" />
                        </Face>
                        <Face className="flex-row! items-end gap-[3px] p-1.5 max-sm:gap-[2px]">
                            {bars.map((height, index) => (
                                <i
                                    key={index}
                                    style={{ height: `${height}%` }}
                                    className="flex-1 rounded-t-[1.5px] bg-(--s-cell-ok) max-sm:last:hidden max-sm:nth-6:hidden"
                                />
                            ))}
                        </Face>
                    </span>
                </span>
            </span>
        </Painted>
    );
}

/** One card on its page, large enough to see where it ends. */
export function CardPicture(theme: Picture) {
    return (
        <Painted {...theme}>
            <span className="grid h-[104px] place-items-center px-[12%] pt-5 pb-6">
                <Face corner="rounded-inner!" className="size-full justify-center gap-2 px-3">
                    <Words className="w-1/2 bg-(--s-fg)" />
                    <i className="block h-3 rounded-sm border border-(--s-control-line) bg-(--s-control)" />
                </Face>
            </span>
        </Painted>
    );
}

/** One corner of a card with a button, large enough to see how round they are. */
export function CornerPicture(theme: Picture) {
    return (
        <Painted {...theme}>
            <span className="block h-[104px] overflow-hidden pt-5 pl-[16%]">
                <Face corner="rounded-tl-lg!" className="h-32 w-full gap-3 border-r-0! p-3">
                    <Words className="w-1/2 bg-(--s-fg)" />
                    <span className="grid h-7 w-3/5 max-w-28 place-items-center rounded-md bg-(--s-accent)">
                        <Words className="w-1/2 bg-(--s-on-accent)" />
                    </span>
                </Face>
            </span>
        </Painted>
    );
}
