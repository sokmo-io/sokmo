import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Segmented } from '@/components/Segmented';
import { COLOUR } from '@/lib/statusPages';
import type {
    StatusPageImage,
    StatusPageImageKind,
    StatusPageLayout,
    StatusPageLook,
    StatusPageTheme,
} from '@/types/models';

import { ImageField } from './ImageField';
import { LayoutPicture } from './LayoutPicture';

const layouts: { value: StatusPageLayout; label: string }[] = [
    { value: 'classic', label: 'Classic' },
    { value: 'compact', label: 'Compact' },
    { value: 'cards', label: 'Cards' },
];

const themes: { value: StatusPageTheme; label: string }[] = [
    { value: 'system', label: 'Automatic' },
    { value: 'light', label: 'Light' },
    { value: 'dark', label: 'Dark' },
];

const parts = [
    { field: 'show_bars', label: 'Uptime bars' },
    { field: 'show_uptime', label: 'Uptime numbers' },
    { field: 'show_past_incidents', label: 'Past incidents' },
] as const;

interface LookTabProps {
    look: StatusPageLook;
    images: StatusPageImage[];
    colourNote: string | null;
    errors: Record<string, string | undefined>;
    onChange: (changes: Partial<StatusPageLook>) => void;
    onImage: (kind: StatusPageImageKind, file: File, image: StatusPageImage) => void;
    onRemoveImage: (kind: StatusPageImageKind) => void;
    /** Left out while the page has the default look. */
    onReset?: () => void;
}

export function LookTab({ look, images, colourNote, errors, onChange, onImage, onRemoveImage, onReset }: LookTabProps) {
    const of = (kind: StatusPageImageKind) => images.find((image) => image.kind === kind);
    const logo = of('logo');
    const picture = (kind: StatusPageImageKind) => ({
        kind,
        image: of(kind),
        error: errors[kind],
        onChoose: (file: File, image: StatusPageImage) => onImage(kind, file, image),
        onRemove: () => onRemoveImage(kind),
    });

    return (
        <div className="flex flex-col gap-5">
            <fieldset role="radiogroup" className="flex min-w-0 flex-col">
                <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Layout</legend>
                <div className="grid grid-cols-3 gap-2">
                    {layouts.map(({ value, label }) => (
                        <label
                            key={value}
                            className="flex min-w-0 cursor-pointer flex-col items-center gap-1 rounded-md border border-line px-1.5 pt-1.5 pb-2 text-[12px] font-medium text-fg-muted transition-colors duration-[120ms] hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)"
                        >
                            <LayoutPicture layout={value} />
                            <input
                                type="radio"
                                name="layout"
                                value={value}
                                checked={look.layout === value}
                                onChange={() => onChange({ layout: value })}
                                className="sr-only"
                            />
                            {label}
                        </label>
                    ))}
                </div>
                {errors['look.layout'] && <ValidationMessage>{errors['look.layout']}</ValidationMessage>}
            </fieldset>

            <div className="flex flex-col items-start gap-1.5">
                <span className="text-[12.5px] font-medium text-fg">Light or dark</span>
                <Segmented
                    filter={false}
                    label="Light or dark"
                    value={look.theme}
                    options={themes}
                    onChange={(theme) => onChange({ theme })}
                />
                {look.theme === 'system' && (
                    <p className="text-[11.5px] leading-normal text-fg-muted">As on the visitor’s device.</p>
                )}
                {errors['look.theme'] && <ValidationMessage>{errors['look.theme']}</ValidationMessage>}
            </div>

            <Field
                label="Main colour"
                hint={
                    look.accent && COLOUR.test(look.accent) && colourNote
                        ? colourNote
                        : 'For links and the button. The colours of the states never change.'
                }
                error={errors['look.accent']}
            >
                {({ id, describedBy, invalid }) => (
                    <div className="flex items-center gap-2">
                        <input
                            type="color"
                            aria-label="Pick the main colour"
                            value={look.accent && COLOUR.test(look.accent) ? look.accent.toLowerCase() : '#5b6573'}
                            onChange={(event) => onChange({ accent: event.target.value })}
                            className="h-8 w-11 shrink-0 cursor-pointer rounded-md border border-line-strong/80 bg-control p-1 pointer-coarse:h-11"
                        />
                        <TextInput
                            id={id}
                            mono
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={look.accent ?? ''}
                            onChange={(event) => onChange({ accent: event.target.value.trim() || null })}
                            maxLength={7}
                            placeholder="#0b5394"
                            autoComplete="off"
                            spellCheck={false}
                            className="max-w-32"
                        />
                        {look.accent && (
                            <Button variant="invisible" onClick={() => onChange({ accent: null })}>
                                Remove<span className="sr-only"> the main colour</span>
                            </Button>
                        )}
                    </div>
                )}
            </Field>

            <ImageField {...picture('logo')} label="Logo" hint="PNG, JPEG or WebP, at most 1 MB." />
            {(logo || of('logo_dark')) && (
                <ImageField
                    {...picture('logo_dark')}
                    label="Logo for dark mode"
                    hint={
                        logo?.clear_on_dark === false && !of('logo_dark')
                            ? 'Your logo is hard to see on a dark page, so it stands on a white plate there. Add a light version to go without.'
                            : 'Only when your logo needs another version on a dark page.'
                    }
                />
            )}
            <ImageField {...picture('icon')} label="Tab icon" hint="For the browser tab. A square one works best." />

            <fieldset className="flex min-w-0 flex-col">
                <legend className="mb-1 text-[12.5px] font-medium text-fg">Show</legend>
                {parts.map(({ field, label }) => (
                    <label
                        key={field}
                        htmlFor={field}
                        className="flex min-h-8 cursor-pointer items-center gap-2.5 text-[12.5px] text-fg-2 pointer-coarse:min-h-11"
                    >
                        <Checkbox
                            id={field}
                            checked={look[field]}
                            onCheckedChange={(checked) => onChange({ [field]: checked })}
                        />
                        {label}
                    </label>
                ))}
            </fieldset>

            {onReset && (
                <div className="border-t border-line-muted pt-4">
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
                </div>
            )}
        </div>
    );
}
