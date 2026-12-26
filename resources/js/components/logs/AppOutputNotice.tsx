import { Link, router } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { breaks } from '@/components/CommandBox';
import { Banner, FormAlert } from '@/components/FormAlert';
import { formatBytes } from '@/lib/format';
import { siteTabHref } from '@/lib/siteParts';
import type { SiteDetail } from '@/types/models';
import type { AppOutput } from '@/types/pages';

const folder = (site: SiteDetail) => `${site.base_dir}/shared/storage/logs`;

const texts: Record<
    NonNullable<AppOutput['log']>,
    (site: SiteDetail, size?: string) => [string, ReactNode, string?]
> = {
    file: (site, size) => [
        'This app writes its log to a file.',
        `Errors do not show here, and the file grows without a limit${size ? `: ${size} now` : ''}.`,
        `${folder(site)}/laravel.log`,
    ],
    days: (site) => ['This app writes its log to a file for each day.', 'Errors do not show here.', folder(site)],
    elsewhere: () => ['This app sends its log to another place.', 'Errors do not show here.'],
    unknown: () => ['This app does not know its log channel.', 'It does not start again with this LOG_CHANNEL.'],
};

/** The way back is saved. */
const LATE: [string, ReactNode, string?] = [
    'The new log settings are saved.',
    'The app uses them after its next restart. Until then, errors may not show here.',
];

const mails = {
    log: 'Mail is written to the log and reaches nobody.',
    unset: 'MAIL_MAILER is not set, so mail reaches nobody.',
};

/** Above the log of a site: what an empty log hides, and the way back. */
export function AppOutputNotice({
    site,
    output: { log, size, mail, waiting },
    canManage,
    locked,
}: {
    site: SiteDetail;
    output: AppOutput;
    canManage: boolean;
    /** Something else changes the site now. */
    locked: boolean;
}) {
    const [saving, setSaving] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const late = waiting && !log;
    if (!log && !mail && !late) return null;

    const live = Boolean(site.release_id);
    const [title, text, place] = log ? texts[log](site, size ? formatBytes(size) : undefined) : late ? LATE : [];
    const mailText = mail && (
        <>
            {mails[mail]}
            {canManage && (
                <>
                    {' '}
                    <Link
                        href={siteTabHref(site.id, 'environment')}
                        className="tap-compact whitespace-nowrap text-accent-fg hover:underline"
                    >
                        Set it up
                    </Link>
                </>
            )}
        </>
    );

    function bringBack() {
        router.post(
            `/sites/${site.id}/environment`,
            { key: 'LOG_CHANNEL', value: 'stderr', restart: live },
            {
                preserveScroll: true,
                onStart: () => {
                    setSaving(true);
                    setError(null);
                },
                onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t save LOG_CHANNEL.'),
                onFinish: () => setSaving(false),
            },
        );
    }

    return (
        <>
            <Banner
                tone={log === 'unknown' ? 'warning' : 'info'}
                title={title}
                actions={
                    log &&
                    canManage && (
                        <ConfirmButton
                            icon="logs"
                            question={`Show the errors of ${site.name} here?`}
                            description={
                                `Sokmo sets LOG_CHANNEL to stderr${live ? ` and restarts the app, then checks ${site.health_path ?? '/up'}. Requests may briefly fail` : ''}.` +
                                (place ? ' What is in the files stays on the server.' : '')
                            }
                            confirmLabel={live ? 'Save and restart' : 'Save'}
                            confirmVariant="primary"
                            busyLabel="Saving"
                            onConfirm={bringBack}
                            busy={saving}
                            disabled={locked}
                        >
                            Show errors here
                        </ConfirmButton>
                    )
                }
            >
                {text && <p>{text}</p>}
                {place && <p className="num text-[11.5px] text-fg-muted">{breaks(place)}</p>}
                {mailText && <p className={title ? 'mt-1' : undefined}>{mailText}</p>}
            </Banner>
            <FormAlert title="Couldn’t change the log" messages={[error]} />
        </>
    );
}
