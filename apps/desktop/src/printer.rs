//! Raw ESC/POS transport for Windows spooler queues and network printers.

use std::io::Write;
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::time::Duration;

use dzybills_domain::{PrintOutput, PrintSettings};

/// The physical destination that accepted a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PrintedTo {
    /// A Windows spooler queue, resolved to its concrete name.
    Windows(String),
    /// A raw TCP printer, normally port 9100.
    Network(String),
}

impl PrintedTo {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Windows(name) => format!("Windows printer {name}"),
            Self::Network(target) => format!("network printer {target}"),
        }
    }
}

/// Submits each requested copy as raw ESC/POS bytes.
///
/// Text-file output is handled by the receipt writer because it also opens the
/// result for the operator.
pub(crate) fn print_raw(settings: &PrintSettings, bytes: &[u8]) -> Result<PrintedTo, String> {
    if bytes.is_empty() {
        return Err("The rendered receipt is empty; nothing was sent to the printer.".to_owned());
    }
    let copies = usize::from(settings.copies.max(1));
    match settings.output {
        PrintOutput::TextFile => {
            Err("Text-file output is written by the receipt file handler.".to_owned())
        }
        PrintOutput::WindowsPrinter => {
            let name = windows::resolve_name(&settings.printer_name)?;
            windows::write_copies(&name, bytes, copies)?;
            Ok(PrintedTo::Windows(name))
        }
        PrintOutput::NetworkPrinter => {
            let host = settings.network_host.trim();
            let target = format!("{host}:{}", settings.network_port);
            network::write_copies(host, settings.network_port, bytes, copies)?;
            Ok(PrintedTo::Network(target))
        }
    }
}

mod network {
    use super::{Duration, Shutdown, TcpStream, ToSocketAddrs, Write};

    /// Sends every copy and closes the connection so the printer releases the job.
    pub(super) fn write_copies(
        host: &str,
        port: u16,
        bytes: &[u8],
        copies: usize,
    ) -> Result<(), String> {
        let addresses = (host, port)
            .to_socket_addrs()
            .map_err(|error| format!("Could not resolve network printer {host}:{port}: {error}"))?;
        let mut last_error = None;
        for address in addresses {
            match TcpStream::connect_timeout(&address, Duration::from_secs(2)) {
                Ok(mut stream) => {
                    stream
                        .set_write_timeout(Some(Duration::from_secs(2)))
                        .map_err(|error| {
                            format!("Could not set the network write timeout: {error}")
                        })?;
                    for _ in 0..copies {
                        stream.write_all(bytes).map_err(|error| {
                            format!("Could not send receipt to {address}: {error}")
                        })?;
                    }
                    stream.flush().map_err(|error| {
                        format!("Could not flush receipt to {address}: {error}")
                    })?;
                    let _ = stream.shutdown(Shutdown::Write);
                    return Ok(());
                }
                Err(error) => last_error = Some(error),
            }
        }
        Err(match last_error {
            Some(error) => format!("Could not connect to network printer {host}:{port}: {error}"),
            None => format!("Could not resolve network printer {host}:{port}."),
        })
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Graphics::Printing::{
        ClosePrinter, DOC_INFO_1W, EndDocPrinter, EndPagePrinter, GetDefaultPrinterW, OpenPrinterW,
        StartDocPrinterW, StartPagePrinter, WritePrinter,
    };

    fn wide(text: &str) -> Vec<u16> {
        OsStr::new(text).encode_wide().chain(Some(0)).collect()
    }

    fn last_error(action: &str) -> String {
        format!("{action}: {}", std::io::Error::last_os_error())
    }

    /// Resolves a blank printer name to the current Windows default.
    pub(super) fn resolve_name(name: &str) -> Result<String, String> {
        let name = name.trim();
        if !name.is_empty() {
            return Ok(name.to_owned());
        }
        let mut length = 0u32;
        // SAFETY: a null buffer with a valid length pointer is the documented
        // size query; the call does not write through the null pointer.
        let _ = unsafe { GetDefaultPrinterW(ptr::null_mut(), &mut length) };
        if length == 0 {
            return Err("No default Windows printer is configured.".to_owned());
        }
        let mut buffer = vec![0u16; length as usize];
        // SAFETY: the buffer has the length returned by the size query.
        let ok = unsafe { GetDefaultPrinterW(buffer.as_mut_ptr(), &mut length) };
        if ok == 0 {
            return Err(last_error("Could not read the default Windows printer"));
        }
        let used = length.saturating_sub(1) as usize;
        Ok(String::from_utf16_lossy(&buffer[..used.min(buffer.len())]))
    }

    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: this handle was opened by OpenPrinterW and is closed once.
            unsafe {
                ClosePrinter(self.0);
            }
        }
    }

    struct Document(HANDLE);

    impl Drop for Document {
        fn drop(&mut self) {
            // SAFETY: this document was started on the guarded printer handle.
            unsafe {
                EndDocPrinter(self.0);
            }
        }
    }

    struct Page(HANDLE);

    impl Drop for Page {
        fn drop(&mut self) {
            // SAFETY: this page was started on the guarded printer handle.
            unsafe {
                EndPagePrinter(self.0);
            }
        }
    }

    /// Opens one Windows print job and writes every copy into it.
    pub(super) fn write_copies(name: &str, bytes: &[u8], copies: usize) -> Result<(), String> {
        let printer_name = wide(name);
        let mut raw_handle: HANDLE = ptr::null_mut();
        // SAFETY: the name is null-terminated and the handle pointer is writable.
        let opened = unsafe { OpenPrinterW(printer_name.as_ptr(), &mut raw_handle, ptr::null()) };
        if opened == 0 {
            return Err(last_error(&format!(
                "Could not open Windows printer {name}"
            )));
        }
        let handle = Handle(raw_handle);
        let doc_name = wide("DzyBills receipt");
        let datatype = wide("RAW");
        let document_info = DOC_INFO_1W {
            pDocName: doc_name.as_ptr().cast_mut(),
            pOutputFile: ptr::null_mut(),
            pDatatype: datatype.as_ptr().cast_mut(),
        };
        // SAFETY: DOC_INFO_1W matches level 1 and all pointers outlive the call.
        let job = unsafe { StartDocPrinterW(handle.0, 1, &document_info) };
        if job == 0 {
            return Err(last_error(&format!(
                "Could not start a print job on {name}"
            )));
        }
        let _document = Document(handle.0);
        for copy in 1..=copies {
            // SAFETY: the document is open and the handle is valid.
            if unsafe { StartPagePrinter(handle.0) } == 0 {
                return Err(last_error(&format!(
                    "Could not start page {copy} on {name}"
                )));
            }
            let _page = Page(handle.0);
            let mut written = 0u32;
            let expected = u32::try_from(bytes.len())
                .map_err(|_| "The receipt exceeds the Windows spooler size limit.".to_owned())?;
            // SAFETY: the buffer pointer and length are valid for the call.
            let ok =
                unsafe { WritePrinter(handle.0, bytes.as_ptr().cast(), expected, &mut written) };
            if ok == 0 || written != expected {
                return Err(last_error(&format!(
                    "Could not write page {copy} to {name} (wrote {written} of {expected} bytes)"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod windows {
    pub(super) fn resolve_name(_name: &str) -> Result<String, String> {
        Err("Windows printer output is available only on Windows.".to_owned())
    }

    pub(super) fn write_copies(_name: &str, _bytes: &[u8], _copies: usize) -> Result<(), String> {
        Err("Windows printer output is available only on Windows.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::TcpListener;

    use dzybills_domain::{PrintOutput, PrintSettings};

    use super::{PrintedTo, print_raw};

    #[test]
    fn network_transport_writes_every_copy_and_closes_the_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let reader = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut received = Vec::new();
            stream.read_to_end(&mut received).unwrap();
            received
        });
        let settings = PrintSettings {
            output: PrintOutput::NetworkPrinter,
            network_host: "127.0.0.1".to_owned(),
            network_port: port,
            copies: 2,
            ..PrintSettings::default()
        };
        let printed = print_raw(&settings, b"\x1b@hello").unwrap();
        let received = reader.join().unwrap();

        assert_eq!(received, b"\x1b@hello\x1b@hello");
        assert_eq!(printed, PrintedTo::Network(format!("127.0.0.1:{port}")));
    }

    #[test]
    fn text_file_output_is_not_a_raw_transport() {
        let settings = PrintSettings::default();
        assert!(print_raw(&settings, b"receipt").is_err());
    }

    #[test]
    fn an_empty_receipt_is_not_sent() {
        let settings = PrintSettings {
            output: PrintOutput::NetworkPrinter,
            network_host: "127.0.0.1".to_owned(),
            ..PrintSettings::default()
        };
        assert!(print_raw(&settings, b"").is_err());
    }
}
