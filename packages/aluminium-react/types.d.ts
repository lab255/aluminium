// How the props of the `@able.online/aluminium` package's components become React's.
import type { ReactElement, ReactNode, Ref } from 'react';
import type { ReadonlySignal, View } from '@able.online/aluminium';

/** A slot takes React's nodes, and a value is given as it is, not as a closure. */
type Given<K, T> = [View] extends [T] ? ReactNode : K extends `on${string}` ? T : Exclude<T, () => unknown>;

/** The plain value among what a prop takes. */
type Plain<T> = Exclude<T, ((...args: never[]) => unknown) | ReadonlySignal<unknown> | undefined>;

/** `defaultText` for `text`. */
type Defaults<P, TwoWay extends keyof P> = {
  [K in TwoWay as `default${Capitalize<K & string>}`]?: Plain<P[K]>;
};

type HandleOf<P> = P extends { handle?: infer H } ? NonNullable<H> : never;

/**
 * The props of a component in React, from those it has in `aluminium`: a slot
 * takes React's nodes, `ref` gives the component's handle, and each prop that
 * the user changes too (`TwoWay`) has a `default…` one for its first value.
 * A signal is still taken for any prop that takes one there.
 */
export type ReactProps<P, TwoWay extends keyof P = never> = {
  [K in keyof P as K extends 'handle' | 'key' ? never : K]: Given<K, P[K]>;
} & Defaults<P, TwoWay> & {
    ref?: Ref<HandleOf<P>>;
    /** Give it the keyboard when it is first shown. */
    autoFocus?: boolean;
  };

/** A component without children. What it shows of others is in its props. */
export interface Leaf<P, TwoWay extends keyof P = never> {
  (props: ReactProps<P, TwoWay> & { children?: never }): ReactElement;
}

/** A component that shows its children. */
export interface Parent<P, TwoWay extends keyof P = never> {
  (props: ReactProps<P, TwoWay> & { children?: ReactNode }): ReactElement;
}

/** Text: no elements, as a `Text` has one style. */
type Words = string | number | bigint | boolean | null | undefined | readonly Words[];

/** `Text`: its text is its children, or the prop `text`. */
export interface TextOf<P extends { text: unknown }> {
  (
    props: ReactProps<Omit<P, 'text'>> &
      ({ text: Given<'text', P['text']>; children?: never } | { text?: never; children?: Words }),
  ): ReactElement;
}
