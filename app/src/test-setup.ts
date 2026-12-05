import '@testing-library/jest-dom/vitest'
import { cleanup } from '@testing-library/react'
import { afterEach, beforeEach } from 'vitest'

// Vitest globals are off, so Testing Library can't register its own cleanup.
afterEach(cleanup)

// Settings persist in localStorage; start every test from the defaults.
beforeEach(() => localStorage.clear())

// jsdom does no layout, so every element measures 0×0 and virtualized lists
// would render no rows. Give elements a window-sized box instead.
Object.defineProperties(HTMLElement.prototype, {
  clientHeight: { configurable: true, get: () => 800 },
  clientWidth: { configurable: true, get: () => 1000 },
})
