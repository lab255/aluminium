import * as long from '@able.online/aluminium';
import { keep, signal } from '@able.online/aluminium';

export { long };
export const count = keep('count', () => signal(0));
