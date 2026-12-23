# Windows testing

Follow [Setup and testing](README.md#setup-and-testing) in the README. These points matter only on Windows:

- Rust is optional. Without it, the viewer is built inside Docker and saved as `bin\workbench-viewer.exe`.
- Smart App Control can block the viewer, because it is built on your PC and not signed. Check it in Windows Security, under App & browser control.
- To build with your own Rust, install the Visual Studio Build Tools with **Desktop development with C++**.
