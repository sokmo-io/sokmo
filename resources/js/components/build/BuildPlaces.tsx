import { useId } from 'react';

import { ChoiceBadge } from '@/components/ChoiceBadge';
import { GitHub, Server, type GlyphComponent } from '@/components/icons';
import { TRUST } from '@/lib/build';
import { cn } from '@/lib/cn';
import type { BuildsOn } from '@/types/models';

/** The two places that can make a release. */
export function BuildPlaces({
    value,
    onChange,
    suggested,
    refused,
    hasFile,
    locked = false,
    labelledBy,
    describedBy,
    invalid = false,
}: {
    value: BuildsOn;
    onChange: (place: BuildsOn) => void;
    /** Nothing when Sokmo does not know enough of the app. */
    suggested?: BuildsOn;
    /** The server cannot build it now. */
    refused: boolean;
    /** Whether the repository has a build file. */
    hasFile: boolean;
    locked?: boolean;
    labelledBy: string;
    describedBy?: string;
    invalid?: boolean;
}) {
    const places: Array<{ place: BuildsOn; name: string; about: string; mark: GlyphComponent }> = [
        {
            place: 'server',
            name: 'On this server',
            about: refused ? 'Not possible yet.' : 'Nothing to set up.',
            mark: Server,
        },
        {
            place: 'github',
            name: 'GitHub Actions',
            about: hasFile ? 'Your repository has the build file.' : 'Needs a build file in your repository.',
            mark: GitHub,
        },
    ];
    const trust = useId();
    return (
        <div className="grid gap-2.5">
            <div
                role="radiogroup"
                aria-labelledby={labelledBy}
                aria-describedby={cn(describedBy, value === 'server' && trust) || undefined}
                aria-invalid={invalid || undefined}
                className="grid gap-2 sm:grid-cols-2 sm:gap-2.5"
            >
                {places.map(({ place, name, about, mark: Mark }) => {
                    const on = place === value;
                    const barred = !on && (locked || (place === 'server' && refused));
                    return (
                        <label
                            key={place}
                            className={cn(
                                'flex min-h-16 min-w-0 items-center gap-3 rounded-lg border px-3.5 py-2.5 transition-[border-color,background-color] duration-150 max-[359px]:gap-2 max-[359px]:px-2.5',
                                'has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)',
                                on ? 'border-accent-fg bg-accent-muted' : 'border-line',
                                barred ? 'cursor-not-allowed' : !on && 'cursor-pointer hover:border-line-strong',
                            )}
                        >
                            <input
                                type="radio"
                                name="builds_on"
                                value={place}
                                checked={on}
                                disabled={barred}
                                onChange={() => onChange(place)}
                                className="sr-only"
                            />
                            <Mark
                                size={22}
                                aria-hidden="true"
                                className={cn(
                                    'shrink-0',
                                    on ? 'text-accent-fg' : 'text-fg-muted',
                                    barred && 'opacity-60',
                                )}
                            />
                            <span className="min-w-0 flex-1">
                                <span
                                    className={cn(
                                        'block text-[13px] leading-5 font-medium',
                                        on ? 'text-fg' : 'text-fg-2',
                                    )}
                                >
                                    {name}
                                </span>
                                <span className="block max-w-lg text-[12px] leading-4 text-pretty text-fg-muted">
                                    {about}
                                </span>
                            </span>
                            {place === suggested && (!refused || value === 'server') && (
                                <ChoiceBadge mark="suggested" />
                            )}
                            {!(place === 'server' && refused && !on) && (
                                <span
                                    aria-hidden="true"
                                    className={cn(
                                        'grid size-4 shrink-0 place-items-center rounded-full border',
                                        on ? 'border-accent-fg' : 'border-fg-subtle',
                                    )}
                                >
                                    {on && <i className="size-2 rounded-full bg-accent-fg" />}
                                </span>
                            )}
                        </label>
                    );
                })}
            </div>
            {value === 'server' && (
                <p id={trust} className="max-w-lg text-[12px] leading-4 text-pretty text-fg-muted">
                    {TRUST}
                </p>
            )}
        </div>
    );
}
