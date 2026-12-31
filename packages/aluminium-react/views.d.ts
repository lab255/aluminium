// The text area, images and shapes for React. In the `@able.online/aluminium` package these
// are builders (`TextArea()`, `Image()`, `Shape()`), whose methods are the props here.
import type { ReactElement } from 'react';
import type {
  AccessibilityRole, Color, ControlSize, Cursor, Dynamic, Figures, FontFamily, Handle, ImageFit, LinearGradient, MenuEntry,
  PointerEvent, PointerEvents, ReadonlySignal, ScrollBars, ShapeOutline, Stroke, TextTabKey, ui,
} from '@able.online/aluminium';
import type { Leaf, ReactProps } from './types.js';

/** What each of them takes. */
interface ViewProps
  extends ui.LayoutProps, Pick<ui.TextInputProps, 'hidden' | 'tooltip' | 'a11yLabel' | 'a11yHelp' | 'a11yHidden' | 'testId' | 'a11ySelected' | 'a11yRequired'> {
  /** The menu a secondary click opens. `true` asks for the platform's own, where the view has one. */
  contextMenu?: boolean | Dynamic<readonly MenuEntry[]>;
  /** The pointer's shape over it. */
  cursor?: Dynamic<Cursor>;
  handle?: Handle;
}

/**
 * Props of {@link TextArea}. To take `fontSize`, `fontFamily` or `controlSize`
 * away again makes the control anew, without what the user typed into one that
 * has only a `defaultText`: give another value instead.
 */
export interface TextAreaProps extends ViewProps {
  /** The text: it shows that, whatever the user types. */
  text?: Dynamic<string>;
  /** Default: `true`. */
  enabled?: Dynamic<boolean>;
  /** No frame and no background, as a note's body. On Windows that is fixed when it is first shown. */
  borderless?: Dynamic<boolean>;
  /** Default: `'auto'`. On Windows that is fixed when it is first shown. */
  scrollBars?: Dynamic<ScrollBars>;
  /** What Tab does. With `'insertsTab'`, for code, Ctrl-Tab leaves it. Default: `'movesFocus'`. */
  tabKey?: Dynamic<TextTabKey>;
  controlSize?: Dynamic<ControlSize>;
  /** In points. */
  fontSize?: Dynamic<number>;
  fontFamily?: Dynamic<FontFamily>;
  /** Default: `'proportional'`. */
  figures?: Dynamic<Figures>;
  /** The user changed the text: all of it. */
  onInput?: (text: string) => void;
  /** It got the keyboard (`true`) or lost it. */
  onFocus?: (focused: boolean) => void;
}

/** Text of several lines, which the user edits. */
export const TextArea: Leaf<TextAreaProps, 'text'>;

interface ImageBaseProps extends ViewProps {
  /** How it is scaled into its frame. Default: `'contain'`. */
  fit?: Dynamic<ImageFit>;
  /** The colour of a symbol or a template image. */
  tint?: Dynamic<Color>;
  /** What assistive technology says it is. */
  a11yRole?: Dynamic<AccessibilityRole>;
}

/** Props of {@link Image}: a `src` or a `symbol`. */
export type ImageProps = ReactProps<ImageBaseProps> &
  (
    | {
        /** The file, by its path: absolute, or from the process's working directory. One that cannot be read shows nothing. */
        src: string | ReadonlySignal<string>;
        symbol?: undefined;
      }
    | {
        /** A symbol of the platform's own, by its name there (an SF Symbol on macOS). For one that is on every platform there is `Icon`. */
        symbol: string | ReadonlySignal<string>;
        src?: undefined;
      }
  ) & { children?: never };

/** A picture from a file, or a symbol. It has no size of its own: give it a `width` and a `height` (100 by 100 without). */
export function Image(props: ImageProps): ReactElement;

/** Props of {@link Shape}. */
export interface ShapeProps extends ViewProps {
  /** The outline, scaled into the frame: `{ viewBox: [8, 8], d: 'M 0 0 L 8 8' }`. */
  path: Dynamic<ShapeOutline>;
  fill?: Dynamic<Color | null>;
  stroke?: Dynamic<Stroke | null>;
  /** A fill that changes along a line. */
  gradient?: Dynamic<LinearGradient | null>;
  /** 0 to 1. */
  opacity?: Dynamic<number>;
  /** Which pointer interactions it tells of. */
  pointerEvents?: Dynamic<PointerEvents>;
  /** Presses and drags, unless `pointerEvents` asks for others. */
  onPointer?: (event: PointerEvent) => void;
}

/** A drawn outline. Without a size of its own it is as big as its `viewBox`. */
export const Shape: Leaf<ShapeProps>;
