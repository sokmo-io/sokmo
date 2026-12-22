import { useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { cn } from '@/lib/cn';
import { cleanDomain, isDomain } from '@/lib/statusDomain';
import { COLOUR, defaultLook, isWebAddress, type StatusPageFields } from '@/lib/statusPages';
import { compact } from '@/lib/validate';
import type {
    DnsTarget,
    StatusPageDomain,
    StatusPageImage,
    StatusPageImageKind,
    StatusPageLook,
    StatusSiteOption,
} from '@/types/models';

import { DetailsTab } from './DetailsTab';
import { Frame } from './Frame';
import { LookTab } from './LookTab';
import { Preview } from './Preview';
import { SitesTab } from './SitesTab';
import { usePreview } from './usePreview';

/** What is sent: the pictures only when they changed. */
type StatusPageData = StatusPageFields &
    Record<StatusPageImageKind, File | null> & { remove_images: StatusPageImageKind[] };

const SLUG = /^[a-z0-9]+(-[a-z0-9]+)*$/;

const tabs = [
    { key: 'sites', label: 'Sites' },
    { key: 'look', label: 'Look' },
    { key: 'details', label: 'Details' },
    // Only where the page does not fit beside the controls.
    { key: 'preview', label: 'Preview' },
] as const;
type Tab = (typeof tabs)[number]['key'];

function tabOf(field: string): Tab {
    if (field.startsWith('sites')) return 'sites';
    return /^(name|slug|indexable|domain|look\.(intro|links))/.test(field) ? 'details' : 'look';
}

interface EditorProps {
    id: string;
    published: boolean;
    initial: StatusPageFields;
    /** The saved pictures. */
    images: StatusPageImage[];
    address: string;
    domainStatus: StatusPageDomain | null;
    record: DnsTarget | undefined;
    options: StatusSiteOption[];
    /** Sites that joined a project of the page after it was last saved. */
    fresh: StatusSiteOption[];
}

export function Editor({
    id,
    published,
    initial,
    images: saved,
    address,
    domainStatus,
    record,
    options,
    fresh,
}: EditorProps) {
    const form = useForm<StatusPageData>({ ...initial, logo: null, logo_dark: null, icon: null, remove_images: [] });
    const [images, setImages] = useState(saved);
    const [publishing, setPublishing] = useState(false);
    const [tab, setTab] = useState<Tab>('sites');
    /** The controls that are open, also while a narrow screen shows the preview. */
    const [open, setOpen] = useState<Tab>('sites');
    const { row, item } = useRovingFocus(tab);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const { data } = form;
    const preview = usePreview({ ...data, images }, options);
    const plain = images.length === 0 && JSON.stringify(data.look) === JSON.stringify(defaultLook);
    const wrong = new Set(Object.keys(errors).map(tabOf));

    function go(next: Tab) {
        setTab(next);
        if (next !== 'preview') setOpen(next);
    }

    /** Opens the first tab with a problem, and puts the focus on it. */
    function showErrors(problems: object) {
        const bad = new Set(Object.keys(problems).map(tabOf));
        const first = tabs.find(({ key }) => bad.has(key));
        if (first) go(first.key);
        focusError();
    }

    function save(publish: boolean) {
        const domain = cleanDomain(data.domain?.name ?? '');
        const problems = compact<string>({
            name: data.name.trim() ? undefined : 'Give the page a name.',
            slug:
                data.slug.length < 3
                    ? 'Use at least 3 characters.'
                    : SLUG.test(data.slug)
                      ? undefined
                      : 'Use small letters, numbers and single dashes.',
            'domain.name': !domain || isDomain(domain) ? undefined : 'Enter a domain, like status.example.com.',
            sites: data.sites.length > 0 ? undefined : 'Choose at least one site.',
            ...Object.fromEntries(
                data.sites.map((site, index) => [
                    `sites.${index}.name`,
                    site.name.trim() ? undefined : 'Give the site a name.',
                ]),
            ),
            'look.accent':
                data.look.accent && !COLOUR.test(data.look.accent)
                    ? 'Write the colour as # and six digits, such as #0b5394.'
                    : undefined,
            ...Object.fromEntries(
                data.look.links.flatMap((link, index) => [
                    [`look.links.${index}.label`, link.label.trim() ? undefined : 'Give the link a text.'],
                    [
                        `look.links.${index}.url`,
                        isWebAddress(link.url) ? undefined : 'Start the address with https:// or http://.',
                    ],
                ]),
            ),
        });
        form.clearErrors();
        if (Object.keys(problems).length > 0) {
            form.setError(problems as Record<keyof StatusPageData, string>);
            showErrors(problems);
            return;
        }
        setPublishing(publish);
        form.transform((fields) => ({ ...fields, domain: { name: domain || null }, publish }));
        form.put(`/status-pages/${id}`, { preserveScroll: true, onError: showErrors });
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        save(false);
    }

    /** Changes the fields, and takes away the errors about them. */
    function change(changes: Partial<StatusPageData>, about: string[] = Object.keys(changes)) {
        form.setData((current) => ({ ...current, ...changes }));
        const stale = Object.keys(errors).filter((key) =>
            about.some((field) => key === field || key.startsWith(`${field}.`)),
        );
        if (stale.length > 0) form.clearErrors(...(stale as (keyof StatusPageData)[]));
    }

    function changeLook(changes: Partial<StatusPageLook>) {
        change(
            { look: { ...data.look, ...changes } },
            Object.keys(changes).map((field) => `look.${field}`),
        );
    }

    function setImage(kind: StatusPageImageKind, file: File, image: StatusPageImage) {
        setImages((current) => [...current.filter((one) => one.kind !== kind), image]);
        change({ [kind]: file, remove_images: data.remove_images.filter((one) => one !== kind) });
    }

    function removeImages(kinds: StatusPageImageKind[], more: Partial<StatusPageData> = {}) {
        setImages((current) => current.filter((one) => !kinds.includes(one.kind)));
        change({
            ...more,
            ...Object.fromEntries(kinds.map((kind) => [kind, null])),
            remove_images: saved
                .map((one) => one.kind)
                .filter((kind) => kinds.includes(kind) || data.remove_images.includes(kind)),
        });
    }

    const panel = (key: Tab) => ({
        role: 'tabpanel',
        id: `editor-${key}`,
        'aria-labelledby': `editor-tab-${key}`,
        hidden: open !== key,
        className: cn('p-4', tab === 'preview' && '@max-[54rem]:hidden'),
    });

    return (
        <Frame
            showing={tab === 'preview'}
            preview={
                <div id="editor-preview">
                    <Preview html={preview.html} images={images} failed={preview.failed} />
                </div>
            }
        >
            <Card as="section" aria-label="Settings of the page">
                <form ref={formRef} onSubmit={submit} noValidate className="flex min-w-0 flex-col">
                    <div
                        {...row}
                        role="tablist"
                        aria-label="Parts of the page"
                        className="flex gap-5 border-b border-line px-4 pt-1"
                    >
                        {tabs.map(({ key, label }) => (
                            <button
                                key={key}
                                {...item(key)}
                                type="button"
                                role="tab"
                                id={`editor-tab-${key}`}
                                aria-selected={tab === key}
                                aria-controls={`editor-${key}`}
                                onClick={() => go(key)}
                                className={cn(
                                    '-mb-px flex h-10 items-center gap-1.5 border-b-2 text-[12.5px] font-medium transition-colors duration-[120ms] focus-inset pointer-coarse:h-11 pointer-coarse:min-w-11!',
                                    tab === key
                                        ? 'border-accent-fg text-fg'
                                        : 'border-transparent text-fg-muted hover:border-line-strong hover:text-fg',
                                    key === 'preview' && '@min-[54rem]:hidden',
                                )}
                            >
                                <span className="trim-text">{label}</span>
                                {wrong.has(key) && (
                                    <span className="size-1.5 rounded-full bg-danger-emphasis">
                                        <span className="sr-only">, has a problem</span>
                                    </span>
                                )}
                            </button>
                        ))}
                    </div>

                    <div {...panel('sites')}>
                        <SitesTab
                            sites={data.sites}
                            options={options}
                            fresh={fresh}
                            errors={errors}
                            onChange={(sites) => change({ sites })}
                        />
                    </div>
                    <div {...panel('look')}>
                        <LookTab
                            look={data.look}
                            images={images}
                            colourNote={preview.colourNote}
                            errors={errors}
                            onChange={changeLook}
                            onImage={setImage}
                            // The dark logo stands in for the logo, so it does not stay alone.
                            onRemoveImage={(kind) => removeImages(kind === 'logo' ? ['logo', 'logo_dark'] : [kind])}
                            onReset={
                                plain
                                    ? undefined
                                    : () => removeImages(['logo', 'logo_dark', 'icon'], { look: defaultLook })
                            }
                        />
                    </div>
                    <div {...panel('details')}>
                        <DetailsTab
                            data={data}
                            address={address}
                            moved={published && data.slug !== initial.slug}
                            domainStatus={domainStatus}
                            published={published}
                            record={record}
                            errors={errors}
                            onChange={change}
                            onLook={changeLook}
                        />
                    </div>

                    <ActionBar sticky cancel={`/status-pages/${id}`} busy={form.processing}>
                        <Button
                            type="submit"
                            variant={published ? 'primary' : 'default'}
                            loading={form.processing && !publishing}
                            loadingText="Saving…"
                            disabled={form.processing}
                        >
                            Save
                        </Button>
                        {!published && (
                            <Button
                                variant="primary"
                                loading={form.processing && publishing}
                                loadingText="Publishing…"
                                disabled={form.processing}
                                onClick={() => save(true)}
                            >
                                Save and publish
                            </Button>
                        )}
                    </ActionBar>
                </form>
            </Card>
        </Frame>
    );
}
