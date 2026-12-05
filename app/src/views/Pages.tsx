// Top-level views that are placeholders until their features land (Search, the
// Housekeeping Crate); they already have their place in navigation and their page
// headers. Browse views and entity pages are in ../browse.
import type { ReactNode } from 'react'

function Page({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <section className="page-body">
      <h1 className="page-title">{title}</h1>
      {children}
    </section>
  )
}

function NotYet({ children }: { children: ReactNode }) {
  return <p className="empty muted">{children}</p>
}

export function CratePage() {
  return (
    <Page title="Housekeeping Crate">
      <NotYet>Everything in your Library that needs attention will gather here.</NotYet>
    </Page>
  )
}

export function SearchPage({ query }: { query: string }) {
  return (
    <Page title={`Results for “${query}”`}>
      <NotYet>Search isn't built yet.</NotYet>
    </Page>
  )
}
