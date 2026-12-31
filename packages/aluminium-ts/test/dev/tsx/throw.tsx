import { ui } from 'aluminium';

interface Far {
  far: string;
}

export const Throw = () => {
  const far: Far = { far: 'far' };
  return ui.Button({
    label: 'Throw',
    onInvoke: () => {
      throw new Error(far.far);
    },
  });
};
