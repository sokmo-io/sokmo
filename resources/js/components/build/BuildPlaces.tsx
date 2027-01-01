import { useId } from 'react';

import { ChoiceRow } from '@/components/ChoiceRow';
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
    value: BuildsOn | 'unknown';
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
                        <ChoiceRow
                            key={place}
                            name="builds_on"
                            value={place}
                            on={on}
                            barred={barred}
                            impossible={place === 'server' && refused && !on}
                            suggested={place === suggested && (!refused || value === 'server')}
                            mark={<Mark size={20} />}
                            title={name}
                            onChoose={() => onChange(place)}
                        >
                            {about}
                        </ChoiceRow>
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
