import { useEffect, useRef } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Plus, X } from '@/components/icons';
import { COLOUR } from '@/lib/statusPages';
import type { StatusPageImage, StatusPageImageKind, StatusPageLook } from '@/types/models';

import { ImageField } from './ImageField';

const LINKS = 5;

interface BrandCardProps {
    look: StatusPageLook;
    images: StatusPageImage[];
    colourNote: string | null;
    errors: Record<string, string | undefined>;
    onChange: (changes: Partial<StatusPageLook>) => void;
    onImage: (kind: StatusPageImageKind, file: File, image: StatusPageImage) => void;
    onRemoveImage: (kind: StatusPageImageKind) => void;
}

export function BrandCard({ look, images, colourNote, errors, onChange, onImage, onRemoveImage }: BrandCardProps) {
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
        <Card as="section" aria-labelledby="brand-title">
            <CardHeader id="brand-title" title="Brand" />
            <div className="flex flex-col gap-4 px-4 pt-1 pb-4">
                <ImageField
                    {...picture('logo')}
                    label="Logo"
                    hint="PNG, JPEG or WebP, at most 1 MB. Sokmo saves it again without hidden details such as the place of a photo."
                />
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
                <ImageField
                    {...picture('icon')}
                    label="Tab icon"
                    hint="The small picture in the browser tab. A square one works best."
                />

                <Field
                    label="Main colour"
                    hint={
                        look.accent && COLOUR.test(look.accent) && colourNote
                            ? colourNote
                            : 'For links, the button and the edge of the page. The colours of the states never change.'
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
                                className="max-w-36"
                            />
                            {look.accent && (
                                <Button variant="invisible" onClick={() => onChange({ accent: null })}>
                                    Remove<span className="sr-only"> the main colour</span>
                                </Button>
                            )}
                        </div>
                    )}
                </Field>

                <Field
                    label="Short text"
                    hint="Under the title, such as what your visitors use these sites for."
                    error={errors['look.intro']}
                >
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={look.intro ?? ''}
                            onChange={(event) => onChange({ intro: event.target.value || null })}
                            maxLength={200}
                            autoComplete="off"
                        />
                    )}
                </Field>

                <Links links={look.links} errors={errors} onChange={(links) => onChange({ links })} />
            </div>
        </Card>
    );
}

function Links({
    links,
    errors,
    onChange,
}: {
    links: StatusPageLook['links'];
    errors: Record<string, string | undefined>;
    onChange: (links: StatusPageLook['links']) => void;
}) {
    const list = useRef<HTMLDivElement>(null);
    const focus = useRef(false);

    useEffect(() => {
        if (!focus.current) return;
        focus.current = false;
        const inputs = list.current?.querySelectorAll<HTMLInputElement>('[data-link] input');
        inputs?.[inputs.length - 2]?.focus();
    }, [links.length]);

    const edit = (index: number, changes: Partial<StatusPageLook['links'][number]>) =>
        onChange(links.map((link, at) => (at === index ? { ...link, ...changes } : link)));

    return (
        <fieldset className="flex min-w-0 flex-col gap-2">
            <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Links</legend>
            <div ref={list} className="flex flex-col gap-3 empty:hidden">
                {links.map((link, index) => {
                    const problems = (['label', 'url'] as const).map((part) => errors[`look.links.${index}.${part}`]);
                    return (
                        <div key={index} data-link className="flex flex-col gap-1.5">
                            <div className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)_auto] items-center gap-2">
                                <TextInput
                                    aria-label={`Text of link ${index + 1}`}
                                    aria-invalid={Boolean(problems[0])}
                                    aria-describedby={problems[0] ? `link-${index}-label` : undefined}
                                    value={link.label}
                                    onChange={(event) => edit(index, { label: event.target.value })}
                                    maxLength={30}
                                    placeholder="Contact support"
                                    autoComplete="off"
                                />
                                <TextInput
                                    type="url"
                                    aria-label={`Address of link ${index + 1}`}
                                    aria-invalid={Boolean(problems[1])}
                                    aria-describedby={problems[1] ? `link-${index}-url` : undefined}
                                    value={link.url}
                                    onChange={(event) => edit(index, { url: event.target.value })}
                                    maxLength={500}
                                    placeholder="https://example.com/help"
                                    autoComplete="off"
                                />
                                <Button
                                    variant="invisible"
                                    icon={X}
                                    onClick={() => onChange(links.filter((_, at) => at !== index))}
                                    className="px-2!"
                                >
                                    <span className="sr-only">Remove link {index + 1}</span>
                                </Button>
                            </div>
                            {problems.map(
                                (problem, at) =>
                                    problem && (
                                        <ValidationMessage key={at} id={`link-${index}-${at === 0 ? 'label' : 'url'}`}>
                                            {problem}
                                        </ValidationMessage>
                                    ),
                            )}
                        </div>
                    );
                })}
            </div>
            {links.length < LINKS && (
                <div>
                    <Button
                        variant="default"
                        icon={Plus}
                        onClick={() => {
                            focus.current = true;
                            onChange([...links, { label: '', url: '' }]);
                        }}
                    >
                        Add a link
                    </Button>
                </div>
            )}
            <p className="text-[11.5px] leading-normal text-fg-muted">
                Up to {LINKS}, at the top of the page. The first one is a button.
            </p>
            {errors['look.links'] && <ValidationMessage>{errors['look.links']}</ValidationMessage>}
        </fieldset>
    );
}
