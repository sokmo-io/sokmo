import { storageOf } from '@/lib/storages';

import { Icon } from './Icon';
import { Cloud } from './icons';
import { ProviderMark } from './icons/Chips';

/** The logo of the service a bucket is at, or a cloud for one that Sokmo does not know. Decorative. */
export function StorageMark({ endpoint, size = 20 }: { endpoint?: string | null; size?: 16 | 18 | 20 }) {
    const provider = endpoint ? storageOf(endpoint).provider : null;
    return provider && provider !== 'aws' ? (
        <ProviderMark provider={provider} size={size} />
    ) : (
        <Icon name={Cloud} size={size} />
    );
}
