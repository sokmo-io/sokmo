import { useState } from 'react';

import { memory, price } from '@/lib/droplets';
import type { DropletSize } from '@/types/pages';

import { Field, ValidationMessage } from './Field';
import { Picker } from './Picker';
import { Skeleton } from './Skeleton';

/** Every size that a droplet can have, with its price, one kind at a time. */
export function DropletSizes({
    name = 'size',
    loading = false,
    sizes,
    value,
    onChange,
    error,
}: {
    name?: string;
    loading?: boolean;
    sizes: DropletSize[];
    value?: string;
    onChange: (slug: string) => void;
    error?: string;
}) {
    const families = [...new Set(sizes.map((size) => size.family))];
    const [picked, setPicked] = useState(sizes.find((size) => size.slug === value)?.family);
    const family = picked && families.includes(picked) ? picked : (families[0] ?? '');
    return (
        <div className="grid gap-3">
            <Field label="Type" hint="Prices are US dollars a month, from DigitalOcean.">
                {({ id, describedBy }) => (
                    <Picker
                        label="Type"
                        id={id}
                        describedBy={describedBy}
                        disabled={loading}
                        value={family}
                        placeholder="Loading…"
                        options={families.map((name) => ({ value: name, label: name }))}
                        onChange={setPicked}
                    />
                )}
            </Field>
            <div
                role="radiogroup"
                aria-label="Size"
                aria-invalid={error ? true : undefined}
                aria-describedby={error ? `${name}-error` : undefined}
                className="@container max-h-[21.5rem] divide-y divide-line overflow-y-auto overscroll-contain rounded-lg border border-line bg-subtle"
            >
                {loading &&
                    // As many as fit in the box.
                    Array.from({ length: 8 }, (_, row) => (
                        <div key={row} aria-hidden="true" className="flex min-h-11 items-center gap-3 px-3 text-ui">
                            <Skeleton className="size-4 rounded-full" />
                            <Skeleton className="w-40" />
                            <Skeleton className="ml-auto w-10" />
                        </div>
                    ))}
                {sizes
                    .filter((size) => size.family === family)
                    .map((size) => (
                        <label
                            key={size.slug}
                            className="flex min-h-11! cursor-pointer items-center gap-3 px-3 py-2 text-ui text-fg-2 transition-colors duration-[120ms] after:hidden! hover:bg-hover has-checked:bg-accent-muted has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-accent-fg"
                        >
                            <input
                                type="radio"
                                name={name}
                                value={size.slug}
                                checked={size.slug === value}
                                onChange={() => onChange(size.slug)}
                                className="size-4 shrink-0 accent-accent-fg"
                            />
                            <span className="grid min-w-0 flex-1 gap-x-4 tabular-nums @sm:grid-cols-[7rem_minmax(0,1fr)]">
                                <span className="font-medium text-fg">{memory(size)} memory</span>
                                <span>
                                    {size.vcpus}&nbsp;vCPU · {size.disk_gb}&nbsp;GB disk
                                </span>
                            </span>
                            <span className="shrink-0 font-medium text-fg tabular-nums">
                                {price(size.price_monthly)}
                            </span>
                        </label>
                    ))}
            </div>
            {error && <ValidationMessage id={`${name}-error`}>{error}</ValidationMessage>}
        </div>
    );
}
