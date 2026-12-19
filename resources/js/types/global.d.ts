import '@inertiajs/core';

import type { FlashMessages, SharedProps } from './shared';

declare module '@inertiajs/core' {
    export interface InertiaConfig {
        sharedPageProps: SharedProps;
        flashDataType: FlashMessages;
    }
}
