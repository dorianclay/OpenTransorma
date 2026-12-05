// The Housekeeping Crate's page, a placeholder until its UI lands (#44); it already
// has its place in navigation and its page header. Browse views and entity pages are
// in ../browse, Search in ../search.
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
