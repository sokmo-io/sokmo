import { useEffect, useRef } from 'react';

import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Plus, X } from '@/components/icons';
import { cleanDomain, isDomain } from '@/lib/statusDomain';
import type { StatusPageFields } from '@/lib/statusPages';
import type { DnsTarget, StatusPageDomain, StatusPageLook } from '@/types/models';

import { DomainStatus, DomainSteps } from './OwnDomain';

const LINKS = 5;

interface DetailsTabProps {
    data: StatusPageFields;
    /** The address before the page's own part. */
    address: string;
    /** Whether visitors have the old address. */
    moved: boolean;
    /** The saved domain as the panel sees it. */
    domainStatus: StatusPageDomain | null;
    published: boolean;
    record: DnsTarget | undefined;
    errors: Record<string, string | undefined>;
    onChange: (changes: Partial<StatusPageFields>) => void;
    onLook: (changes: Partial<StatusPageLook>) => void;
}

export function DetailsTab({
    data,
    address,
    moved,
    domainStatus,
    published,
    record,
    errors,
    onChange,
    onLook,
}: DetailsTabProps) {
    return (
        <div className="flex flex-col gap-5">
            <Field label="Name" hint="The title visitors see." error={errors.name}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={data.name}
                        onChange={(event) => onChange({ name: event.target.value })}
                        maxLength={80}
                        autoComplete="off"
                    />
                )}
            </Field>
            <Field label="Short text" hint="Under the title. Leave it empty for none." error={errors['look.intro']}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={data.look.intro ?? ''}
                        onChange={(event) => onLook({ intro: event.target.value || null })}
                        maxLength={200}
                        autoComplete="off"
                    />
                )}
            </Field>
            <Field
                label="Address"
                hint={
                    moved ? (
                        <span className="text-attention-fg">Links to the old address stop working when you save.</span>
                    ) : (
                        <span className="[overflow-wrap:anywhere]">
                            {address}
                            <strong className="font-medium text-fg">{data.slug}</strong>
                        </span>
                    )
                }
                error={errors.slug}
            >
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        mono
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={data.slug}
                        onChange={(event) => onChange({ slug: event.target.value.toLowerCase() })}
                        maxLength={64}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                    />
                )}
            </Field>
            <OwnDomain
                name={data.domain?.name ?? ''}
                saved={domainStatus}
                published={published}
                record={record}
                error={errors['domain.name']}
                onChange={(name) => onChange({ domain: { name: name || null } })}
            />
            <Links links={data.look.links} errors={errors} onChange={(links) => onLook({ links })} />
            <label
                htmlFor="indexable"
                className="flex min-h-8 cursor-pointer items-center gap-2.5 text-[12.5px] text-fg-2 pointer-coarse:min-h-11"
            >
                <Checkbox
                    id="indexable"
                    checked={data.indexable}
                    onCheckedChange={(checked) => onChange({ indexable: checked })}
                />
                Let search engines list this page
            </label>
        </div>
    );
}

/** One field, which opens into the steps once it holds a domain that visitors cannot use yet. */
function OwnDomain({
    name,
    saved,
    published,
    record,
    error,
    onChange,
}: {
    name: string;
    saved: StatusPageDomain | null;
    published: boolean;
    record: DnsTarget | undefined;
    error?: string;
    onChange: (name: string) => void;
}) {
    const domain = cleanDomain(name);
    const same = saved !== null && saved.name === domain;
    return (
        <div className="flex flex-col gap-3">
            <Field
                label="Own domain"
                hint={
                    saved?.live && !same ? (
                        <span className="text-attention-fg">Links to {saved.name} stop working when you save.</span>
                    ) : (
                        'Optional. Visitors open the page at a domain of yours, like status.example.com.'
                    )
                }
                error={error}
            >
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        mono
                        inputMode="url"
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={name}
                        onChange={(event) => onChange(event.target.value)}
                        onBlur={() => domain !== name && onChange(domain)}
                        maxLength={300}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                    />
                )}
            </Field>
            {same && <DomainStatus domain={saved} published={published} record={record} />}
            {isDomain(domain) && !(same && saved.state === 'ready') && (
                <DomainSteps domain={domain} record={record}>
                    {same
                        ? 'The panel looks again by itself. New records usually work after a few minutes, sometimes after a day.'
                        : 'Save the page here. The panel then looks for the record by itself, sets up HTTPS and tells you when the domain is ready. That usually takes a few minutes, sometimes a day.'}
                </DomainSteps>
            )}
        </div>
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
            <div ref={list} className="flex flex-col gap-3.5 empty:hidden">
                {links.map((link, index) => {
                    const problems = (['label', 'url'] as const).map((part) => errors[`look.links.${index}.${part}`]);
                    return (
                        <div key={index} data-link className="flex flex-col gap-1.5">
                            <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-1 gap-y-1.5">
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
                                <Button
                                    variant="invisible"
                                    icon={X}
                                    onClick={() => onChange(links.filter((_, at) => at !== index))}
                                    className="px-2!"
                                >
                                    <span className="sr-only">Remove link {index + 1}</span>
                                </Button>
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
