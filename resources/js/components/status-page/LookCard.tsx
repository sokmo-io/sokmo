import { ConfirmButton } from '@/components/Actions';
import { Card, CardHeader } from '@/components/Card';
import { CheckboxCard } from '@/components/Checkbox';
import { Choice, ValidationMessage } from '@/components/Field';
import type { StatusPageImage, StatusPageLayout, StatusPageLook, StatusPageTheme } from '@/types/models';

import { PageFrame } from './PageFrame';

const layouts: { value: StatusPageLayout; label: string; description: string }[] = [
    { value: 'classic', label: 'Classic', description: 'A list with a bar for each day' },
    { value: 'compact', label: 'Compact', description: 'One line for each site' },
    { value: 'cards', label: 'Cards', description: 'A card for each site' },
];

const themes: { value: StatusPageTheme; label: string; description: string }[] = [
    { value: 'system', label: 'The visitor’s own', description: 'Light or dark, as on their device' },
    { value: 'light', label: 'Light', description: 'For everybody' },
    { value: 'dark', label: 'Dark', description: 'For everybody' },
];

const parts = [
    { field: 'show_bars', label: 'Uptime bars', description: 'What happened on each day' },
    { field: 'show_uptime', label: 'Uptime numbers', description: 'The share of good checks, such as 99.95%' },
    { field: 'show_past_incidents', label: 'Past incidents', description: 'The last 7 days, and the history page' },
] as const;

interface LookCardProps {
    look: StatusPageLook;
    /** `null` while there are no sites to picture the layouts with. */
    html: string | null;
    images: StatusPageImage[];
    errors: Record<string, string | undefined>;
    onChange: (changes: Partial<StatusPageLook>) => void;
    /** Left out while the page has the default look. */
    onReset?: () => void;
}

export function LookCard({ look, html, images, errors, onChange, onReset }: LookCardProps) {
    return (
        <Card as="section" aria-labelledby="look-title">
            <CardHeader
                id="look-title"
                title="Look"
                actions={
                    onReset && (
                        <ConfirmButton
                            size="sm"
                            question="Go back to the default look?"
                            description="The layout, colours, logo, text and links go back to how a new page starts. Your sites, their groups and the address stay. Visitors see it when you save."
                            confirmLabel="Use the default look"
                            confirmVariant="primary"
                            onConfirm={onReset}
                        >
                            Back to the default look
                        </ConfirmButton>
                    )
                }
            />
            <div className="flex flex-col gap-4 px-4 pt-1 pb-4">
                <fieldset role="radiogroup" className="flex min-w-0 flex-col">
                    <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Layout</legend>
                    <div className="grid grid-cols-3 gap-2 max-sm:grid-cols-1">
                        {layouts.map((layout) => (
                            <label
                                key={layout.value}
                                className="flex min-w-0 cursor-pointer overflow-hidden sm:flex-col rounded-md border border-line transition-colors duration-[120ms] hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)"
                            >
                                {html && (
                                    <PageFrame
                                        still
                                        title={`The ${layout.label} layout`}
                                        html={html}
                                        images={images}
                                        layout={layout.value}
                                        width={760}
                                        className="h-44 border-line max-sm:h-32 max-sm:w-36 max-sm:shrink-0 max-sm:border-r sm:border-b"
                                    />
                                )}
                                <span className="flex items-start gap-2.5 px-2.5 py-2">
                                    <input
                                        type="radio"
                                        name="layout"
                                        value={layout.value}
                                        checked={look.layout === layout.value}
                                        onChange={() => onChange({ layout: layout.value })}
                                        className="mt-0.5 size-4 shrink-0 accent-accent focus-visible:outline-none"
                                    />
                                    <span className="flex min-w-0 flex-col gap-0.5">
                                        <span className="text-[12.5px] font-medium text-fg">{layout.label}</span>
                                        <span className="text-[12px] leading-snug text-fg-muted">
                                            {layout.description}
                                        </span>
                                    </span>
                                </span>
                            </label>
                        ))}
                    </div>
                    {!html && (
                        <p className="mt-2 text-[11.5px] leading-normal text-fg-muted">
                            Add a site to see a small picture of each layout.
                        </p>
                    )}
                    {errors['look.layout'] && <ValidationMessage>{errors['look.layout']}</ValidationMessage>}
                </fieldset>

                <Choice
                    legend="Light or dark"
                    name="theme"
                    value={look.theme}
                    options={themes}
                    onChange={(theme) => onChange({ theme })}
                    error={errors['look.theme']}
                />

                <fieldset className="flex min-w-0 flex-col gap-2">
                    <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Show</legend>
                    {parts.map((part) => (
                        <CheckboxCard
                            key={part.field}
                            label={part.label}
                            description={part.description}
                            checked={look[part.field]}
                            onCheckedChange={(checked) => onChange({ [part.field]: checked })}
                        />
                    ))}
                    <p className="text-[11.5px] leading-normal text-fg-muted">
                        For a short page with only the state, turn off the bars and the numbers. Open incidents always
                        show.
                    </p>
                </fieldset>
            </div>
        </Card>
    );
}
