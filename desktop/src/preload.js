// Exposes only what the GUI needs to adapt its layout. No Node or IPC access.
const { contextBridge } = require("electron");

contextBridge.exposeInMainWorld("gittemDesktop", { platform: process.platform });
