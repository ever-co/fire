// SPDX-License-Identifier: Apache-2.0
// Every sentence of the shell's own pages, in British English (spec F16, D-F16-22, D-F16-23).
//
// What `fire` itself said — its sentence and its code — is not here: it is drawn as it came.
// The product is "Ever Fire™" on first mention.

export const enGB = {
  product: 'Ever Fire™',
  fireCommand: 'At a terminal, the same is:',
  fireSaid: 'Fire says:',
  code: 'Code',
  exitCode: 'exit code',
  openInBrowser: 'Open in the browser instead',
  tryAgain: 'Try again',
  waiting: 'Waiting for the desktop app…',

  live: {
    title: 'Start Fire from USB',
    intro: 'Fire will check this PC and suggest an engine. The included 4B model and setup guide work without an internet connection.',
    storage: 'USB storage',
    space: (free: string, total: string) => `${free} free of ${total}`,
    unavailable: 'USB space unavailable. Check again before downloading.',
    low: 'Less than 1 GiB is free. Choose a smaller download or prepare a larger drive.',
    extra: (count: number) => count === 1 ? '1 optional file on this drive' : `${count} optional files on this drive`,
    partial: (count: number) => count === 1 ? '1 interrupted download' : `${count} interrupted downloads`,
    resume: 'Reconnect and retry the same plan. Fire checks partial files before resuming.',
    privacy: 'Downloads stay on this USB without encryption. Session settings, API keys and approvals disappear at shutdown.',
    network: 'Network',
    status: {
      connected: 'Connected',
      limited: 'Local network only',
      disconnected: 'No active connection',
      disabled: 'Networking off',
      unknown: 'Connection status unavailable'
    },
    check: 'Check again',
    picker: 'Connect to a network…',
    pickerHelp: 'Choose a network with the arrow keys and Enter. Exit the list to return here.',
    offline: 'Start offline',
    online: 'Start with this connection',
    unchanged: 'Start without changing connections',
    choice: 'Starting offline turns off connections managed by NetworkManager. You can reconnect later from the Fire Live menu.',
    consent: 'For offline setup, choose the included Qwen3.5 4B model. Review the files and space required before approving a plan.',
    recovery: 'If a download stops',
    help: 'Open Fire Live → USB storage and downloads to check space or reconnect. If a signature or checksum fails, use a fresh verified copy.',
    waiting: 'Checking the USB and network…',
    opening: 'Starting Fire…',
    pickerOpen: 'Waiting for the network picker…',
    errors: {
      offline_denied: 'Fire could not confirm that networking is off. Check again or continue with the current network settings.',
      network_denied: 'Networking could not be enabled. Check the adapter or start offline.',
      network_closed: 'The network picker closed or could not start. Check the connection and try again.',
      session: 'Fire could not record the session on this boot. Restart Fire from the menu.',
      busy: 'A network change is already in progress. Try again when it finishes.',
      other: 'Fire could not check this session. Try again or restart Fire from the menu.'
    }
  },

  notSetUp: {
    heading: 'Fire is not set up on this account',
    says: 'Ever Fire runs in the background on this account, so that programs on this computer can use its models without this window open.',
    does: 'Setting it up registers Fire to start when you sign in, and starts it now. Nothing else is installed, and nothing leaves this computer.',
    button: 'Set up Fire',
    command: '`fire service install`'
  },

  stopped: {
    heading: 'Fire is stopped',
    says: 'Programs that use models on this computer get no answer until Fire is started again.',
    button: 'Start Fire',
    command: '`fire service start`'
  },

  notAnswering: {
    heading: 'Fire is starting',
    says: 'Fire runs but its page does not answer yet. This happens for a moment after it starts.',
    again: (seconds: number): string => (seconds === 1 ? 'The app tries again in 1 second.' : `The app tries again in ${String(seconds)} seconds.`),
    command: '`fire status`'
  },

  problem: {
    heading: 'Ever Fire cannot show its page',
    states: {
      HANDSHAKE_FAILED: 'The desktop app did not respond. Reload this window or restart the app.',
      FIRE_NOT_FOUND: 'This app is incomplete: the `fire` program is not beside it. Install Ever Fire again.',
      FIRE_NOT_RUNNABLE: 'The `fire` program beside this app does not start. Install Ever Fire again.',
      STATE_NEWER: 'A newer version of Ever Fire wrote this computer’s settings. Install the newer version.',
      PERMISSION_DENIED: 'Ever Fire cannot read its settings on this account.',
      PROBLEM: 'Fire could not do what was asked.'
    },
    unknown: 'Something the app does not know stopped it from showing Fire’s page.'
  },

  about: {
    heading: 'About Ever Fire',
    shell: 'This app',
    fire: 'Fire',
    licence: 'Ever Fire is open source under the Apache License 2.0.',
    warranty: 'It comes as is, without any warranty. You use it at your own risk.',
    trademark: 'Ever Fire™ is a trademark of Ever Co. LTD',
    older: 'This window is from an older version than Fire. It is replaced when Ever Fire is installed again.'
  }
} as const;

export type Words = typeof enGB;
export const words: Words = enGB;
