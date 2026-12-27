import { ThemePicture } from '@/components/appearance/ThemePicture';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { Switch } from '@/components/SiteSettingsFields';
import { followAccount, pickForAll, useAccountTheme, type AccountState } from '@/hooks/useAccountTheme';
import { lookState, lookTheme, useLook, type State } from '@/hooks/useTheme';

const says: Partial<Record<AccountState, string>> = {
    failed: 'Not saved in your account yet. Sokmo tries again with the next page.',
    full: 'Only in this browser: your account has no room for this theme.',
    off: 'This browser keeps its own theme.',
};

export function AccountSwitch() {
    const { state } = useAccountTheme();
    // The card above asks first.
    if (state === 'guest' || state === 'ask') return null;
    return (
        <Switch
            label="Same on all your devices"
            description={says[state] ?? 'A new browser has your theme as soon as you sign in.'}
            checked={state !== 'off'}
            disabled={state === 'asking'}
            onChange={(on) => void followAccount(on)}
        />
    );
}

/** This browser and the account had different themes from before. Both stay until somebody chooses. */
export function WhichTheme() {
    const { state, look } = useAccountTheme();
    // Not what is only tried out: that one is nowhere yet.
    const { kept: here } = useLook();
    if (state !== 'ask' || look === null) return null;
    return (
        <Card as="section" aria-labelledby="which">
            <CardHeader
                id="which"
                icon="palette"
                title="Which theme everywhere?"
                actions={
                    <Button size="sm" variant="invisible" onClick={() => void followAccount(false)}>
                        Keep both
                    </Button>
                }
            />
            <CardBody className="grid grid-cols-2 gap-2.5 sm:max-w-xl">
                <Side from="This browser" look={here} onUse={() => pickForAll('browser')} />
                <Side from="Your account" look={lookState(look)} onUse={() => pickForAll('account')} />
            </CardBody>
        </Card>
    );
}

function Side({ from, look, onUse }: { from: string; look: State; onUse: () => void }) {
    const theme = lookTheme(look);
    return (
        <div className="flex min-w-0 flex-col gap-2 rounded-lg border border-line bg-subtle p-1.5">
            <ThemePicture theme={theme} own={look[theme.base].id === 'own'} />
            <p className="min-w-0 px-1 text-[13px]">
                <span className="block text-[12px] text-fg-muted">{from}</span>
                <span className="block truncate font-medium">{theme.name}</span>
            </p>
            <Button
                size="sm"
                variant="default"
                onClick={onUse}
                aria-label={`Use this: ${theme.name}, ${from.toLowerCase()}`}
            >
                Use this
            </Button>
        </div>
    );
}
