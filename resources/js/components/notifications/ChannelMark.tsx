import { Icon } from '@/components/Icon';
import { Mail, Webhook } from '@/components/icons';
import { BrandMark } from '@/components/icons/Chips';
import type { IconSize } from '@/components/icons/glyph';
import type { SavedChannelType } from '@/types/models';

/** Where a channel sends to: a service's mark in its own colours, or an icon where there is no brand. Decorative. */
export function ChannelMark({ type, size = 16 }: { type: SavedChannelType; size?: IconSize }) {
    if (type === 'unknown') return <Icon name="bell" size={size} />;
    if (type === 'webhook' || type === 'email') return <Icon name={type === 'email' ? Mail : Webhook} size={size} />;
    return <BrandMark name={type} size={size} />;
}
