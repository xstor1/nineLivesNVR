import { mount } from "svelte";
import "@fontsource-variable/host-grotesk/wght.css";
import "./app.css";
import App from "./App.svelte";
import { getTheme, setTheme } from "./theme.ts";

setTheme(getTheme());
const target = document.getElementById("app");
if (target) mount(App, { target });
