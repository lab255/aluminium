// The text area, images, shapes, boxes, scroll views and spacers for React. In the
// `@able.online/aluminium` package these are builders (`TextArea()`, `Image()`), whose methods are
// the props here. `Box` is the builder `Surface()`.
import type { ReactElement } from 'react';
import type {
  AccessibilityRange, AccessibilityRole, Alignment, Color, ControlSize, CornerRadii, Cursor, Dynamic, Edges, Figures, FocusRingVisibility, FontFamily, Handle, ImageFit,
  Justification, KeyEvent, LinearGradient, Material, MenuEntry, PointerEvent, PointerEvents, ReadonlySignal, ScrollBars, Shadow, ShapeOutline, Stroke,
  TextTabKey, ui,
} from '@able.online/aluminium';
import type { Leaf, Parent, ReactProps } from './types.js';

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

/** Props of {@link Box}. */
export interface BoxProps extends ViewProps {
  /** Space around its children. */
  padding?: Dynamic<Edges>;
  /** Space between its children. */
  gap?: Dynamic<number>;
  /** How its children are placed from left to right. */
  align?: Dynamic<Alignment>;
  /** How its children are spread from top to bottom. */
  justify?: Dynamic<Justification>;
  background?: Dynamic<Color>;
  /** It is seen with a `borderWidth`. */
  borderColor?: Dynamic<Color>;
  /** In points. */
  borderWidth?: Dynamic<number>;
  /** One radius for every corner, or one for each. What is in it is cut to that. */
  cornerRadius?: Dynamic<number | CornerRadii>;
  /** A material of the platform's behind it, where there is one. */
  material?: Dynamic<Material | null>;
  shadow?: Dynamic<Shadow | null>;
  /** 0 to 1, for it and all that is in it. */
  opacity?: Dynamic<number>;
  /** Whether it takes the keyboard. Default: with `onInvoke` or `onKeyDown`, yes. */
  focusable?: Dynamic<boolean>;
  /** Whether it has a focus ring while it has the keyboard. With `'hidden'`, show in another way where the focus is. Default: `'platform'`. */
  focusRing?: Dynamic<FocusRingVisibility>;
  /** Which pointer interactions it tells of. */
  pointerEvents?: Dynamic<PointerEvents>;
  /** What assistive technology says it is. On Linux the first one stays. */
  a11yRole?: Dynamic<AccessibilityRole>;
  /** The value of a control that you draw, for assistive technology: with the `a11yRole` `'slider'` or `'spinButton'`. */
  a11yRange?: Dynamic<AccessibilityRange | null>;
  /** It was clicked, or Space was pressed in it. */
  onInvoke?: () => void;
  /** Presses and drags, unless `pointerEvents` asks for others. */
  onPointer?: (event: PointerEvent) => void;
  /** The pointer came over it (`true`) or left it. */
  onHover?: (hovered: boolean) => void;
  /** It got the keyboard (`true`) or lost it. */
  onFocus?: (focused: boolean) => void;
  /** A key was pressed while it had the keyboard: it, and not a field in it. */
  onKeyDown?: (event: KeyEvent) => void;
  /** Assistive technology set the value of its `a11yRange`. */
  onAdjust?: (value: number) => void;
}

/**
 * A bare box that you draw yourself: it has no look but what you give it. For the
 * theme's (a card, a group, a toolbar) there is `Surface`. It stacks its children.
 */
export const Box: Parent<BoxProps>;

/** Props of {@link Scroll}. */
export interface ScrollProps extends ViewProps {
  /** Default: `'auto'`, the platform's. */
  scrollBars?: Dynamic<ScrollBars>;
}

/** Shows one view, and scrolls it up and down where it is too high. It takes the space there is, unless it is given a size or `grow={false}`. */
export const Scroll: Parent<ScrollProps>;

/** Props of {@link Spacer}. */
export interface SpacerProps {
  /** In points. Without, it takes the space that is left. */
  size?: number | ReadonlySignal<number>;
  hidden?: Dynamic<boolean>;
}

/** Empty space in a stack. */
export function Spacer(props: Omit<ReactProps<SpacerProps>, 'ref' | 'autoFocus'> & { children?: never }): ReactElement;
