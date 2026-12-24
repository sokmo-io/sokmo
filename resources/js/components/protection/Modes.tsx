import { ChoiceBadge } from '@/components/ChoiceBadge';
import { Eye, Shield, ShieldX, type GlyphComponent } from '@/components/icons';
import { Spinner } from '@/components/Spinner';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { useShownBusy } from '@/hooks/useShownBusy';
import { cn } from '@/lib/cn';
import type { ProtectionMode } from '@/types/models';

const modes: Record<ProtectionMode, { name: string; about: string; mark: GlyphComponent }> = {
    off: { name: 'Off', about: 'Checks nothing.', mark: ShieldX },
    watch: { name: 'Watch', about: 'Counts for 7 days. Refuses nobody.', mark: Eye },
    on: { name: 'On', about: 'Refuses what it finds.', mark: Shield },
};

/**
 * Off, Watch and On. A press saves at once, so the arrow keys only move between them: each change goes
 * to the server.
 */
export function Modes({
    mode,
    saving,
    locked,
    onlyOff = false,
    suggest,
    onChoose,
}: {
    mode: ProtectionMode;
    /** The one that is on its way. */
    saving?: ProtectionMode;
    locked: boolean;
    /** The server cannot do the others. */
    onlyOff?: boolean;
    /** Nobody chose anything yet, so each says what it does also on a phone. */
    suggest: boolean;
    onChoose: (mode: ProtectionMode) => void;
}) {
    const { row, item } = useRovingFocus(mode);
    const busy = useShownBusy(saving !== undefined);
    return (
        <div
            {...row}
            role="radiogroup"
            aria-label="Protection"
            aria-readonly={locked || undefined}
            className={cn('grid gap-2 sm:grid-cols-3 sm:gap-2.5', !suggest && 'max-sm:grid-cols-3 max-sm:gap-1.5')}
        >
            {(Object.keys(modes) as ProtectionMode[]).map((one) => {
                const { name, about, mark: Mark } = modes[one];
                const on = one === (saving ?? mode);
                const barred = locked || (onlyOff && one !== 'off');
                return (
                    <button
                        key={one}
                        {...item(one)}
                        type="button"
                        role="radio"
                        aria-checked={on}
                        aria-label={`${name}. ${about}`}
                        disabled={barred && !on}
                        onClick={() => {
                            if (!barred && saving === undefined && one !== mode) onChoose(one);
                        }}
                        className={cn(
                            'focus-inset flex min-w-0 items-center gap-3 rounded-lg border text-left transition-[border-color,background-color] duration-[120ms]',
                            suggest
                                ? 'min-h-16 px-3.5 py-2.5'
                                : 'min-h-16 px-3.5 py-2.5 max-sm:min-h-12 max-sm:justify-center max-sm:gap-[7px] max-sm:px-1.5 max-sm:py-0',
                            on ? 'border-accent-fg bg-accent-muted' : 'border-line bg-panel',
                            barred ? 'cursor-default' : !on && 'hover:border-line-strong',
                            barred && !on && 'opacity-60',
                        )}
                    >
                        <span
                            className={cn(
                                'grid size-6 shrink-0 place-items-center lg:max-[1199px]:hidden',
                                !suggest && 'max-sm:size-[18px]',
                                on ? 'text-accent-fg' : 'text-fg-muted',
                            )}
                        >
                            {busy && one === saving ? (
                                <Spinner size={18} />
                            ) : (
                                <Mark size={22} className={cn(!suggest && 'max-sm:size-[17px]')} />
                            )}
                        </span>
                        <span
                            className={cn(
                                'flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1',
                                !suggest && 'max-sm:flex-none',
                            )}
                        >
                            <span className="min-w-0 flex-[1_1_120px]">
                                <span
                                    className={cn(
                                        'block text-[13px] leading-5 font-medium',
                                        on ? 'text-fg' : 'text-fg-2',
                                    )}
                                >
                                    {name}
                                </span>
                                <span
                                    className={cn(
                                        'block text-[12px] leading-4 text-pretty text-fg-muted',
                                        !suggest && 'max-sm:hidden',
                                    )}
                                >
                                    {about}
                                </span>
                            </span>
                            {suggest && one === 'watch' && <ChoiceBadge mark="suggested" />}
                        </span>
                        <span
                            aria-hidden="true"
                            className={cn(
                                'grid size-4 shrink-0 place-items-center rounded-full border',
                                on ? 'border-accent-fg' : 'border-fg-subtle',
                                !suggest && 'max-sm:hidden',
                            )}
                        >
                            {on && <i className="size-2 rounded-full bg-accent-fg" />}
                        </span>
                    </button>
                );
            })}
        </div>
    );
}
