import { mount } from 'svelte';
import '@fontsource/ibm-plex-sans/400.css';
import '@fontsource/ibm-plex-sans/600.css';
import '@fontsource/ibm-plex-sans-condensed/700.css';
import '@fontsource/ibm-plex-mono/400.css';
import './app.css';
import Root from './Root.svelte';

export default mount(Root, { target: document.getElementById('app')! });
