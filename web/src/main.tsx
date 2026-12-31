import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App.tsx';
import { takeLinkKey } from './entrance.ts';
import './style.css';

const root = document.getElementById('root');
if (!root) throw Error('#root がありません');
const linkKey = takeLinkKey(window.location, window.history);
createRoot(root).render(
  <StrictMode>
    <App linkKey={linkKey} />
  </StrictMode>,
);
