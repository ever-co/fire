// SPDX-License-Identifier: Apache-2.0
// An act that takes something away is confirmed in words, once (spec F14, D-F14-9).
//
// The dialog says, in the catalogue's fixed words and with the object's name from its document,
// what will happen and what will not. Its first button does nothing (`Cancel`) and has focus when
// it opens; `Escape` closes it; focus returns to the button that opened it. Only the second
// button sends.

import { createUniqueId, type JSX } from 'solid-js';

import { board as words } from '../../i18n/locale';

export function Confirm(props: {
  /** The button that opens the dialog. */
  trigger: string;
  /** The dialog's heading, which names it. */
  heading: string;
  /** What will happen and what will not. */
  children: JSX.Element;
  /** The button that sends. */
  confirm: string;
  onConfirm: () => void;
  disabled?: boolean;
}): JSX.Element {
  const id = `confirm-${createUniqueId()}`;
  let dialog: HTMLDialogElement | undefined;
  let opener: HTMLButtonElement | undefined;
  const close = (): void => {
    if (dialog?.open === true && typeof dialog.close === 'function') dialog.close();
    dialog?.removeAttribute('open');
    opener?.focus();
  };
  const open = (): void => {
    if (dialog === undefined) return;
    if (typeof dialog.showModal === 'function') dialog.showModal();
    else dialog.setAttribute('open', '');
    dialog.querySelector<HTMLButtonElement>('button[data-act="cancel"]')?.focus();
  };
  return (
    <>
      <button ref={(element) => (opener = element)} type="button" disabled={props.disabled === true} onClick={open}>
        {props.trigger}
      </button>
      <dialog
        ref={(element) => (dialog = element)}
        aria-labelledby={id}
        onCancel={(event) => {
          event.preventDefault();
          close();
        }}
        onKeyDown={(event) => {
          if (event.key === 'Escape') {
            event.preventDefault();
            close();
          }
        }}
      >
        <h2 id={id}>{props.heading}</h2>
        {props.children}
        <p class="actions">
          <button type="button" data-act="cancel" onClick={close}>
            {words.cancel}
          </button>
          <button
            type="button"
            class="primary"
            data-act="confirm"
            onClick={() => {
              close();
              props.onConfirm();
            }}
          >
            {props.confirm}
          </button>
        </p>
      </dialog>
    </>
  );
}
