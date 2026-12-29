// PROTOTYPE (#180), throwaway. See NOTES.md.
import { createRoot } from 'react-dom/client'
import '../../index.css'
import './prototype.css'
import App from '../../App'
import { install } from './fakeBackend'
import { Switcher } from './Switcher'

install()
createRoot(document.getElementById('root')!).render(
  <>
    <App />
    <Switcher />
  </>,
)
