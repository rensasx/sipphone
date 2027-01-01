// Run by the installer before it replaces or removes the program: the installed program asks the
// user and has the running app quit. Windows Installer reads 1 as "go on" and 2 as "cancelled".
function closeRunning() {
  var program = Session.Property("INSTALLFOLDER") + Session.Property("ProductName") + ".exe";
  if (!new ActiveXObject("Scripting.FileSystemObject").FileExists(program)) {
    return 1;
  }
  // Below 3 the installer shows nothing, so nothing is asked either.
  var quiet = Number(Session.Property("UILevel")) < 3 ? " --quiet" : "";
  var command = '"' + program + '" --quit-for-setup' + quiet;
  return new ActiveXObject("WScript.Shell").Run(command, 1, true) === 0 ? 1 : 2;
}
