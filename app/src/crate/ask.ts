// Asking a yes/no question in the shared dialog, as a promise.
import { createElement } from 'react'
import { openDialog } from '../playlists/store'
import { ConfirmDialog } from './Dialogs'

/** Resolves true when the user picks `action`, false on Cancel. */
export function ask(title: string, message: string, action: string): Promise<boolean> {
  return new Promise((resolve) => {
    openDialog((close) =>
      createElement(ConfirmDialog, {
        title,
        message,
        action,
        onAnswer: (yes: boolean) => {
          close()
          resolve(yes)
        },
      }),
    )
  })
}
