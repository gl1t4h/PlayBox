// Small helper for tools/create-self-signed-cert.sh.
//
// Adds a code-signing certificate (from a PFX generated with openssl) to the
// current user's Personal certificate store and trusts its public certificate
// in the current user's Root and TrustedPublisher stores. Uses the .NET
// Framework certificate store APIs directly so no interactive Windows security
// prompt is involved for the CurrentUser stores.
//
// Commands:
//   CertStoreTool install <pfx-file> <password> <cer-file>
//   CertStoreTool trust   <cer-file>
//   CertStoreTool status  <cer-file>
//   CertStoreTool remove  <cer-file>
//
// "trust" adds the public certificate to CurrentUser\Root and
// CurrentUser\TrustedPublisher (Windows shows a confirmation dialog for the
// Root store add). "install" also adds the certificate and private key to
// CurrentUser\My.
//
// Exit code 0 means the requested state was reached (for status: the
// certificate is in My with a private key and in Root and TrustedPublisher).

using System;
using System.Security.Cryptography.X509Certificates;

class CertStoreTool
{
    static int Main(string[] args)
    {
        try
        {
            if (args.Length == 4 && args[0] == "install")
            {
                return Install(args[1], args[2], args[3]) ? 0 : 1;
            }
            if (args.Length == 2 && (args[0] == "status" || args[0] == "remove" || args[0] == "trust"))
            {
                X509Certificate2 cer = new X509Certificate2(args[1]);
                if (args[0] == "status")
                {
                    return PrintStatus(cer) ? 0 : 1;
                }
                if (args[0] == "trust")
                {
                    RemoveOtherCertsWithSubject(cer.Subject, cer.Thumbprint);
                    AddToStore(StoreName.Root, cer, "Root");
                    AddToStore(StoreName.TrustedPublisher, cer, "TrustedPublisher");
                    return PrintStatus(cer) ? 0 : 1;
                }
                return Remove(cer);
            }
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("CertStoreTool error: " + e.Message);
            return 1;
        }
        Console.Error.WriteLine("usage: CertStoreTool install <pfx-file> <password> <cer-file>");
        Console.Error.WriteLine("       CertStoreTool trust|status|remove <cer-file>");
        return 2;
    }

    static X509Certificate2 FindInStore(X509Store store, string thumbprint)
    {
        X509Certificate2Collection found = store.Certificates.Find(
            X509FindType.FindByThumbprint, thumbprint, false);
        return found.Count > 0 ? found[0] : null;
    }

    static bool Install(string pfxPath, string password, string cerPath)
    {
        X509Certificate2Collection pfx = new X509Certificate2Collection();
        pfx.Import(pfxPath, password,
            X509KeyStorageFlags.UserKeySet | X509KeyStorageFlags.PersistKeySet);
        X509Certificate2 withKey = null;
        foreach (X509Certificate2 c in pfx)
        {
            if (c.HasPrivateKey) { withKey = c; break; }
        }
        if (withKey == null)
        {
            Console.Error.WriteLine("error: PFX contains no certificate with a private key");
            return false;
        }
        X509Certificate2 cer = new X509Certificate2(cerPath);
        if (!string.Equals(cer.Thumbprint, withKey.Thumbprint, StringComparison.OrdinalIgnoreCase))
        {
            Console.Error.WriteLine("error: PFX certificate thumbprint " + withKey.Thumbprint +
                " does not match " + cerPath + " thumbprint " + cer.Thumbprint);
            return false;
        }

        // Keep one PlayBox certificate per store: remove certificates with the
        // same subject and a different thumbprint so signtool /n PlayBox cannot
        // pick a stale certificate.
        RemoveOtherCertsWithSubject(cer.Subject, cer.Thumbprint);

        X509Store my = new X509Store(StoreName.My, StoreLocation.CurrentUser);
        my.Open(OpenFlags.ReadWrite);
        try
        {
            X509Certificate2 existing = FindInStore(my, withKey.Thumbprint);
            if (existing == null || !existing.HasPrivateKey)
            {
                my.Add(withKey);
                Console.WriteLine("Added certificate and private key to CurrentUser\\My.");
            }
            else
            {
                Console.WriteLine("Certificate and private key already in CurrentUser\\My.");
            }
        }
        finally { my.Close(); }

        AddToStore(StoreName.Root, cer, "Root");
        AddToStore(StoreName.TrustedPublisher, cer, "TrustedPublisher");

        return PrintStatus(cer);
    }

    static void RemoveOtherCertsWithSubject(string subject, string keepThumbprint)
    {
        StoreName[] names = new StoreName[] { StoreName.My, StoreName.TrustedPublisher, StoreName.Root };
        for (int i = 0; i < names.Length; i++)
        {
            X509Store store = new X509Store(names[i], StoreLocation.CurrentUser);
            bool opened = false;
            try
            {
                store.Open(OpenFlags.ReadWrite);
                opened = true;
                X509Certificate2Collection found = store.Certificates.Find(
                    X509FindType.FindBySubjectDistinguishedName, subject, false);
                foreach (X509Certificate2 c in found)
                {
                    if (!string.Equals(c.Thumbprint, keepThumbprint, StringComparison.OrdinalIgnoreCase))
                    {
                        store.Remove(c);
                        Console.WriteLine("Removed old certificate " + c.Thumbprint +
                            " from CurrentUser\\" + names[i] + ".");
                    }
                }
            }
            catch (Exception e)
            {
                if (opened) { throw; }
                Console.Error.WriteLine("warning: could not check CurrentUser\\" + names[i] +
                    " for old certificates: " + e.Message);
            }
            finally { if (opened) { store.Close(); } }
        }
    }

    static void AddToStore(StoreName name, X509Certificate2 cert, string label)
    {
        X509Store store = new X509Store(name, StoreLocation.CurrentUser);
        store.Open(OpenFlags.ReadWrite);
        try
        {
            if (FindInStore(store, cert.Thumbprint) == null)
            {
                store.Add(cert);
                Console.WriteLine("Added public certificate to CurrentUser\\" + label + ".");
            }
            else
            {
                Console.WriteLine("Public certificate already in CurrentUser\\" + label + ".");
            }
        }
        finally { store.Close(); }
    }

    static bool PrintStatus(X509Certificate2 cer)
    {
        Console.WriteLine("Subject:    " + cer.Subject);
        Console.WriteLine("Thumbprint: " + cer.Thumbprint);
        bool myOk = false, rootOk = false, pubOk = false;

        X509Store my = new X509Store(StoreName.My, StoreLocation.CurrentUser);
        my.Open(OpenFlags.ReadOnly);
        try
        {
            X509Certificate2 found = FindInStore(my, cer.Thumbprint);
            if (found != null && found.HasPrivateKey)
            {
                myOk = true;
                Console.WriteLine("CurrentUser\\My:               present with private key");
            }
            else if (found != null)
            {
                Console.WriteLine("CurrentUser\\My:               present WITHOUT private key");
            }
            else
            {
                Console.WriteLine("CurrentUser\\My:               missing");
            }
        }
        finally { my.Close(); }

        X509Store root = new X509Store(StoreName.Root, StoreLocation.CurrentUser);
        root.Open(OpenFlags.ReadOnly);
        try
        {
            rootOk = FindInStore(root, cer.Thumbprint) != null;
            Console.WriteLine("CurrentUser\\Root:             " + (rootOk ? "present (trusted root)" : "missing"));
        }
        finally { root.Close(); }

        X509Store pub = new X509Store(StoreName.TrustedPublisher, StoreLocation.CurrentUser);
        pub.Open(OpenFlags.ReadOnly);
        try
        {
            pubOk = FindInStore(pub, cer.Thumbprint) != null;
            Console.WriteLine("CurrentUser\\TrustedPublisher: " + (pubOk ? "present" : "missing"));
        }
        finally { pub.Close(); }

        bool ok = myOk && rootOk && pubOk;
        Console.WriteLine(ok ? "Status: installed and trusted for the current user." :
            "Status: NOT fully installed/trusted for the current user.");
        return ok;
    }

    static int Remove(X509Certificate2 cer)
    {
        bool allOk = true;
        StoreName[] names = new StoreName[] { StoreName.My, StoreName.TrustedPublisher, StoreName.Root };
        string[] labels = new string[] { "My", "TrustedPublisher", "Root" };
        for (int i = 0; i < names.Length; i++)
        {
            X509Store store = new X509Store(names[i], StoreLocation.CurrentUser);
            store.Open(OpenFlags.ReadWrite);
            try
            {
                X509Certificate2Collection found = store.Certificates.Find(
                    X509FindType.FindByThumbprint, cer.Thumbprint, false);
                if (found.Count == 0)
                {
                    Console.WriteLine("CurrentUser\\" + labels[i] + ": not present");
                }
                else
                {
                    foreach (X509Certificate2 c in found) { store.Remove(c); }
                    Console.WriteLine("Removed from CurrentUser\\" + labels[i] + ".");
                }
            }
            catch (Exception e)
            {
                allOk = false;
                Console.Error.WriteLine("Could not remove from CurrentUser\\" + labels[i] + ": " + e.Message);
            }
            finally { store.Close(); }
        }
        return allOk ? 0 : 1;
    }
}
